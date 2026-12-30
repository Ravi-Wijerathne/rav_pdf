//! Collaboration, Threaded Comments, and Review Workflows conforming to ISO 32000-1 Clause 12.5.
//!
//! Traceability:
//! - FR-08.3.2 (Threaded replies via `/IRT` and `/RT`)
//! - FR-08.3.3 (Review status: resolved, accepted, rejected, cancelled, completed)
//! - FR-08.3.4 (Filter annotations by type, author, date, status, color)
//! - FR-08.3.5 (Sort annotations by page, date, author, type)
//! - FR-31.3 (Merge annotations from multiple reviewer copies into a single master)
//! - FR-31.4 (Compare annotations between reviewer copies)
//! - FR-31.5 (Generate annotation summary reports exportable as CSV or structured report)

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use ravpdf_annot::{add_annotation_to_page, get_page_annotations, Annotation, AnnotationType};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfName, PdfString};
use serde::{Deserialize, Serialize};

/// Review workflow status values per FR-08.3.3 and ISO 32000-1 Table 172.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewStatus {
    Resolved,
    Accepted,
    Rejected,
    Cancelled,
    Completed,
    None,
}

impl ReviewStatus {
    /// Returns the PDF `(/StateModel, /State)` pair.
    pub fn state_model_and_name(&self) -> (&'static str, &'static str) {
        match self {
            Self::Resolved => ("Review", "Resolved"),
            Self::Accepted => ("Review", "Accepted"),
            Self::Rejected => ("Review", "Rejected"),
            Self::Cancelled => ("Review", "Cancelled"),
            Self::Completed => ("Review", "Completed"),
            Self::None => ("Review", "None"),
        }
    }
}

/// Sort key for organizing review comments (FR-08.3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentSortKey {
    Page,
    Date,
    Author,
    Type,
}

/// Filter criteria for narrowing review comments (FR-08.3.4).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommentFilter {
    pub annot_type: Option<String>,
    pub author: Option<String>,
    /// Case-insensitive substring/prefix matched against `modified_date`.
    pub date_contains: Option<String>,
    pub status: Option<String>,
    pub color: Option<(f32, f32, f32)>,
    pub color_tolerance: f32,
}

/// Threaded discussion node anchored at a root comment (FR-08.3.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommentThread {
    pub root: ReviewComment,
    pub replies: Vec<CommentThread>,
}

/// Structured representation of a review comment or markup item (FR-08.3, FR-31.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// 0-based page index.
    pub page_index: usize,
    /// Author / Reviewer who created the markup.
    pub author: String,
    /// Classification name (e.g., "Text", "Highlight", "FreeText", "Stamp", "Link").
    pub comment_type: String,
    /// Text content or review note.
    pub contents: String,
    /// Bounding rectangle in PDF coordinates [x1, y1, x2, y2].
    pub rect: [f64; 4],
    /// Review status (e.g. "Accepted", "Rejected", "Resolved").
    pub status: Option<String>,
    /// Modification (`/M`) or creation (`/CreationDate`) timestamp string, if present.
    #[serde(default)]
    pub modified_date: Option<String>,
    /// Underlying annotation indirect object ID.
    #[serde(default)]
    pub id: Option<ObjectId>,
    /// Parent annotation ID referenced by `/IRT` (In Reply To).
    #[serde(default)]
    pub in_reply_to: Option<ObjectId>,
    /// Relationship type (`/RT`), typically `"R"` for Reply or `"Group"`.
    #[serde(default)]
    pub reply_type: Option<String>,
    /// PDF `/StateModel` (e.g. `"Review"` or `"Marked"`).
    #[serde(default)]
    pub state_model: Option<String>,
    /// RGB annotation color (`/C`).
    #[serde(default)]
    pub color: Option<(f32, f32, f32)>,
}

/// Discrepancy comparison between reviewer and master copies (FR-31.4).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnnotationDiff {
    pub unique_to_reviewer: Vec<ReviewComment>,
    pub unique_to_master: Vec<ReviewComment>,
    pub matching_comments: Vec<ReviewComment>,
}

/// Retrieves all review comments and markup items across the entire document (FR-08.3.1, FR-31.5).
pub fn get_document_comments(doc: &PdfDocument) -> Result<Vec<ReviewComment>> {
    let mut comments = Vec::new();
    let total_pages = doc.page_count();

    for page_idx in 0..total_pages {
        let annots = get_page_annotations(doc, page_idx).unwrap_or_default();
        for annot in annots {
            let author = annot
                .author
                .clone()
                .unwrap_or_else(|| "Anonymous".to_string());
            let contents = annot.contents.clone().unwrap_or_default();
            let comment_type = annot.annot_type.subtype_name().to_string();

            let (status, state_model, modified_date, in_reply_to, reply_type) = annot
                .id
                .and_then(|id| doc.objects.get(&id))
                .and_then(Object::as_dict)
                .map(|dict| {
                    let state = dict.get_str("State");
                    let model = dict.get_str("StateModel");
                    let date = dict.get_str("M").or_else(|| dict.get_str("CreationDate"));
                    let irt = dict.get("IRT").and_then(Object::as_reference);
                    let rt = dict.get_name("RT").map(ToOwned::to_owned);
                    (state, model, date, irt, rt)
                })
                .unwrap_or((None, None, None, None, None));

            comments.push(ReviewComment {
                page_index: page_idx,
                author,
                comment_type,
                contents,
                rect: annot.rect,
                status,
                modified_date,
                id: annot.id,
                in_reply_to,
                reply_type,
                state_model,
                color: annot.color,
            });
        }
    }

    Ok(comments)
}

/// Creates a threaded reply annotation linked to `parent_annot_id` via `/IRT` and `/RT /R` (FR-08.3.2).
pub fn reply_to_comment(
    doc: &mut PdfDocument,
    parent_annot_id: ObjectId,
    author: &str,
    text: &str,
) -> Result<ObjectId> {
    if text.trim().is_empty() {
        return Err(PdfError::InvalidStructure(
            "Reply text cannot be empty".into(),
        ));
    }

    let mut owner_page = None;
    for (page_idx, pid) in doc.page_ids().into_iter().enumerate() {
        let found = doc
            .get_object(pid)
            .and_then(Object::as_dict)
            .and_then(|pd| pd.get("Annots"))
            .and_then(|a| doc.resolve(a))
            .and_then(Object::as_array)
            .map(|arr| {
                arr.iter()
                    .any(|x| x.as_reference() == Some(parent_annot_id))
            })
            .unwrap_or(false);
        if found {
            owner_page = Some(page_idx);
            break;
        }
    }
    let page_idx = owner_page.ok_or_else(|| {
        PdfError::InvalidStructure(format!(
            "Parent annotation {} {} R not found on any page",
            parent_annot_id.number, parent_annot_id.generation
        ))
    })?;

    let parent_rect = doc
        .get_object(parent_annot_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_array("Rect"))
        .and_then(|arr| {
            if arr.len() >= 4 {
                Some([
                    arr[0].as_f64()?,
                    arr[1].as_f64()?,
                    arr[2].as_f64()?,
                    arr[3].as_f64()?,
                ])
            } else {
                None
            }
        })
        .unwrap_or([0.0, 0.0, 20.0, 20.0]);

    let mut reply = Annotation::new(AnnotationType::Text, parent_rect);
    reply.author = Some(author.to_string());
    reply.contents = Some(text.to_string());
    let reply_id = add_annotation_to_page(doc, page_idx, &reply)?;

    let pdf_date = format!("D:{}Z", Utc::now().format("%Y%m%d%H%M%S"));
    if let Some(dict) = doc.get_object_mut(reply_id).and_then(Object::as_dict_mut) {
        dict.insert("IRT", Object::Reference(parent_annot_id));
        dict.insert("RT", PdfName::new("R"));
        dict.insert("M", PdfString::from_str(&pdf_date));
    }

    Ok(reply_id)
}

/// Updates the review status (`/State`, `/StateModel`, `/M`) on an annotation (FR-08.3.3).
pub fn set_comment_status(
    doc: &mut PdfDocument,
    annot_id: ObjectId,
    status: ReviewStatus,
) -> Result<()> {
    let dict = doc
        .get_object_mut(annot_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| {
            PdfError::InvalidStructure(format!(
                "Annotation {} {} R not found",
                annot_id.number, annot_id.generation
            ))
        })?;
    let (model, state) = status.state_model_and_name();
    let pdf_date = format!("D:{}Z", Utc::now().format("%Y%m%d%H%M%S"));
    dict.insert("StateModel", PdfString::from_str(model));
    dict.insert("State", PdfString::from_str(state));
    dict.insert("M", PdfString::from_str(&pdf_date));
    Ok(())
}

/// Organizes document comments into recursive reply threads based on `/IRT` references (FR-08.3.2).
pub fn get_comment_threads(doc: &PdfDocument) -> Result<Vec<CommentThread>> {
    let comments = get_document_comments(doc)?;
    let by_id: HashMap<ObjectId, ReviewComment> = comments
        .iter()
        .filter_map(|c| c.id.map(|id| (id, c.clone())))
        .collect();

    let mut children_map: HashMap<ObjectId, Vec<ObjectId>> = HashMap::new();
    let mut roots: Vec<ReviewComment> = Vec::new();
    for c in &comments {
        if let (Some(parent), Some(cid)) = (c.in_reply_to, c.id) {
            if by_id.contains_key(&parent) && parent != cid {
                children_map.entry(parent).or_default().push(cid);
                continue;
            }
        }
        roots.push(c.clone());
    }

    fn build_node(
        comment: ReviewComment,
        by_id: &HashMap<ObjectId, ReviewComment>,
        children_map: &HashMap<ObjectId, Vec<ObjectId>>,
        visited: &mut HashSet<ObjectId>,
    ) -> CommentThread {
        let mut replies = Vec::new();
        if let Some(cid) = comment.id {
            if visited.insert(cid) {
                if let Some(child_ids) = children_map.get(&cid) {
                    for &child_id in child_ids {
                        if !visited.contains(&child_id) {
                            if let Some(child) = by_id.get(&child_id) {
                                replies.push(build_node(
                                    child.clone(),
                                    by_id,
                                    children_map,
                                    visited,
                                ));
                            }
                        }
                    }
                }
            }
        }
        CommentThread {
            root: comment,
            replies,
        }
    }

    let mut visited = HashSet::new();
    Ok(roots
        .into_iter()
        .map(|root| build_node(root, &by_id, &children_map, &mut visited))
        .collect())
}

/// Filters comments by type, author, date substring, status, and RGB color tolerance (FR-08.3.4).
pub fn filter_comments(comments: &[ReviewComment], filter: &CommentFilter) -> Vec<ReviewComment> {
    let tol = if filter.color_tolerance > 0.0 {
        filter.color_tolerance
    } else {
        0.05
    };
    comments
        .iter()
        .filter(|c| {
            if let Some(ref ty) = filter.annot_type {
                if !c.comment_type.eq_ignore_ascii_case(ty) {
                    return false;
                }
            }
            if let Some(ref author) = filter.author {
                if !c
                    .author
                    .to_ascii_lowercase()
                    .contains(&author.to_ascii_lowercase())
                {
                    return false;
                }
            }
            if let Some(ref date_pat) = filter.date_contains {
                let d = c.modified_date.as_deref().unwrap_or("");
                if !d
                    .to_ascii_lowercase()
                    .contains(&date_pat.to_ascii_lowercase())
                {
                    return false;
                }
            }
            if let Some(ref st) = filter.status {
                let cur = c.status.as_deref().unwrap_or("");
                if !cur.eq_ignore_ascii_case(st) {
                    return false;
                }
            }
            if let Some((fr, fg, fb)) = filter.color {
                match c.color {
                    Some((cr, cg, cb))
                        if (cr - fr).abs() <= tol
                            && (cg - fg).abs() <= tol
                            && (cb - fb).abs() <= tol => {}
                    _ => return false,
                }
            }
            true
        })
        .cloned()
        .collect()
}

/// Sorts review comments in place by page, date, author, or type (FR-08.3.5).
pub fn sort_comments(comments: &mut [ReviewComment], key: CommentSortKey, ascending: bool) {
    comments.sort_by(|a, b| {
        let ord = match key {
            CommentSortKey::Page => a.page_index.cmp(&b.page_index),
            CommentSortKey::Date => a
                .modified_date
                .as_deref()
                .unwrap_or("")
                .cmp(b.modified_date.as_deref().unwrap_or("")),
            CommentSortKey::Author => a
                .author
                .to_ascii_lowercase()
                .cmp(&b.author.to_ascii_lowercase()),
            CommentSortKey::Type => a
                .comment_type
                .to_ascii_lowercase()
                .cmp(&b.comment_type.to_ascii_lowercase()),
        };
        if ascending {
            ord
        } else {
            ord.reverse()
        }
    });
}

/// Exports review comments as an RFC 4180 compliant CSV document (FR-31.5).
pub fn export_comments_to_csv(comments: &[ReviewComment]) -> String {
    let mut csv = String::new();
    csv.push_str("Page,Author,Type,Status,BoundingBox,Comment\n");

    for c in comments {
        let bbox = format!(
            "[{:.1}, {:.1}, {:.1}, {:.1}]",
            c.rect[0], c.rect[1], c.rect[2], c.rect[3]
        );
        let page_label = (c.page_index + 1).to_string();
        let status = c.status.as_deref().unwrap_or("Unspecified");

        csv.push_str(&format!(
            "{},{},{},{},{},{}\n",
            escape_csv_field(&page_label),
            escape_csv_field(&c.author),
            escape_csv_field(&c.comment_type),
            escape_csv_field(status),
            escape_csv_field(&bbox),
            escape_csv_field(&c.contents)
        ));
    }

    csv
}

/// Merges annotations from a reviewer copy into a master PDF document (FR-31.3).
///
/// Returns the number of new annotations imported.
pub fn merge_reviewer_annotations(
    master: &mut PdfDocument,
    reviewer: &PdfDocument,
) -> Result<usize> {
    let mut imported_count = 0;
    let page_count = master.page_count().min(reviewer.page_count());

    for page_idx in 0..page_count {
        let master_annots = get_page_annotations(master, page_idx).unwrap_or_default();
        let reviewer_annots = get_page_annotations(reviewer, page_idx).unwrap_or_default();

        for rev_annot in reviewer_annots {
            let already_exists = master_annots.iter().any(|m| {
                m.annot_type == rev_annot.annot_type
                    && (m.rect[0] - rev_annot.rect[0]).abs() < 1.0
                    && (m.rect[1] - rev_annot.rect[1]).abs() < 1.0
                    && (m.rect[2] - rev_annot.rect[2]).abs() < 1.0
                    && (m.rect[3] - rev_annot.rect[3]).abs() < 1.0
                    && m.contents == rev_annot.contents
            });

            if !already_exists {
                let mut new_annot = Annotation::new(rev_annot.annot_type.clone(), rev_annot.rect);
                new_annot.contents = rev_annot.contents.clone();
                new_annot.author = rev_annot.author.clone();
                new_annot.color = rev_annot.color;
                new_annot.opacity = rev_annot.opacity;

                add_annotation_to_page(master, page_idx, &new_annot)?;
                imported_count += 1;
            }
        }
    }

    Ok(imported_count)
}

/// Compares annotations between master and reviewer documents (FR-31.4).
pub fn compare_reviewer_comments(
    master: &PdfDocument,
    reviewer: &PdfDocument,
) -> Result<AnnotationDiff> {
    let master_comments = get_document_comments(master)?;
    let reviewer_comments = get_document_comments(reviewer)?;

    let mut diff = AnnotationDiff::default();

    for rev in &reviewer_comments {
        let matched = master_comments.iter().any(|m| comments_match(m, rev));
        if matched {
            diff.matching_comments.push(rev.clone());
        } else {
            diff.unique_to_reviewer.push(rev.clone());
        }
    }

    for m in &master_comments {
        let matched = reviewer_comments.iter().any(|rev| comments_match(m, rev));
        if !matched {
            diff.unique_to_master.push(m.clone());
        }
    }

    Ok(diff)
}

fn comments_match(a: &ReviewComment, b: &ReviewComment) -> bool {
    a.page_index == b.page_index
        && a.comment_type == b.comment_type
        && (a.rect[0] - b.rect[0]).abs() < 1.0
        && (a.rect[1] - b.rect[1]).abs() < 1.0
        && (a.rect[2] - b.rect[2]).abs() < 1.0
        && (a.rect[3] - b.rect[3]).abs() < 1.0
        && a.author == b.author
        && a.status == b.status
        && a.contents == b.contents
}

/// Helper to sanitize CSV field with proper RFC 4180 quotation.
fn escape_csv_field(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r') {
        let escaped = field.replace('"', "\"\"");
        format!("\"{}\"", escaped)
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_comments_summary_csv_and_merge() {
        let mut master = PdfDocument::new();
        master.add_blank_page(612.0, 792.0);

        let mut reviewer = PdfDocument::new();
        reviewer.add_blank_page(612.0, 792.0);

        let mut note = Annotation::new(AnnotationType::Text, [100.0, 600.0, 130.0, 630.0]);
        note.contents = Some("Please revise paragraph 2.".into());
        note.author = Some("Lead Editor".into());
        add_annotation_to_page(&mut reviewer, 0, &note).expect("add note");

        let comments = get_document_comments(&reviewer).expect("get comments");
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author, "Lead Editor");
        assert_eq!(comments[0].contents, "Please revise paragraph 2.");

        let csv = export_comments_to_csv(&comments);
        assert!(csv.contains("Lead Editor"));
        assert!(csv.contains("Please revise paragraph 2."));
        assert!(csv.contains("Page,Author,Type"));

        let diff = compare_reviewer_comments(&master, &reviewer).expect("compare comments");
        assert_eq!(diff.unique_to_reviewer.len(), 1);
        assert_eq!(diff.matching_comments.len(), 0);

        let merged_count =
            merge_reviewer_annotations(&mut master, &reviewer).expect("merge comments");
        assert_eq!(merged_count, 1);

        let diff_after = compare_reviewer_comments(&master, &reviewer).expect("compare after");
        assert_eq!(diff_after.unique_to_reviewer.len(), 0);
        assert_eq!(diff_after.matching_comments.len(), 1);
    }

    #[test]
    fn test_comments_reads_dates_state_and_matches_full_fields() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let mut note = Annotation::new(AnnotationType::Text, [10.0, 20.0, 40.0, 50.0]);
        note.contents = Some("Check wording".into());
        note.author = Some("Alice".into());
        let id = add_annotation_to_page(&mut doc, 0, &note).expect("add annot");

        if let Some(dict) = doc.objects.get_mut(&id).and_then(Object::as_dict_mut) {
            dict.insert("M", PdfString::from_str("D:20261229120000Z"));
            dict.insert("State", PdfString::from_str("Accepted"));
        }

        let comments = get_document_comments(&doc).expect("get comments");
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].status.as_deref(), Some("Accepted"));
        assert_eq!(
            comments[0].modified_date.as_deref(),
            Some("D:20261229120000Z")
        );

        let base = &comments[0];
        let mut diff_x2 = base.clone();
        diff_x2.rect[2] = 60.0;
        let mut diff_y2 = base.clone();
        diff_y2.rect[3] = 70.0;
        let mut diff_author = base.clone();
        diff_author.author = "Bob".into();
        let mut diff_status = base.clone();
        diff_status.status = Some("Rejected".into());

        assert!(comments_match(base, base));
        assert!(!comments_match(base, &diff_x2));
        assert!(!comments_match(base, &diff_y2));
        assert!(!comments_match(base, &diff_author));
        assert!(!comments_match(base, &diff_status));
    }

    #[test]
    fn test_threaded_replies_status_filter_and_sort() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);

        let mut root_note = Annotation::new(AnnotationType::Text, [10.0, 20.0, 30.0, 40.0]);
        root_note.author = Some("Zoe".into());
        root_note.contents = Some("Clarify clause 4".into());
        root_note.color = Some((1.0, 0.0, 0.0));
        let root_id = add_annotation_to_page(&mut doc, 1, &root_note).expect("add root");

        let reply_id = reply_to_comment(&mut doc, root_id, "Alice", "Will clarify today")
            .expect("reply to root");
        let _nested = reply_to_comment(&mut doc, reply_id, "Bob", "Thanks!").expect("nested reply");
        set_comment_status(&mut doc, root_id, ReviewStatus::Resolved).expect("set status");

        let threads = get_comment_threads(&doc).expect("threads");
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].root.status.as_deref(), Some("Resolved"));
        assert_eq!(threads[0].root.state_model.as_deref(), Some("Review"));
        assert_eq!(threads[0].replies.len(), 1);
        assert_eq!(threads[0].replies[0].replies.len(), 1);
        assert_eq!(threads[0].replies[0].replies[0].root.author, "Bob");

        let mut all = get_document_comments(&doc).unwrap();
        let filtered = filter_comments(
            &all,
            &CommentFilter {
                status: Some("resolved".into()),
                color: Some((1.0, 0.0, 0.0)),
                color_tolerance: 0.05,
                ..Default::default()
            },
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].author, "Zoe");

        sort_comments(&mut all, CommentSortKey::Author, true);
        assert_eq!(all[0].author, "Alice");
        assert_eq!(all[2].author, "Zoe");
    }
}
