//! Merge, Split, and Combine operations conforming to ISO 32000-1.
//!
//! Traceability: FR-07.1 - FR-07.7.

use crate::pages::{extract_pages, insert_pages_from_document};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfString};
use ravpdf_core::outline::{get_document_bookmarks, Bookmark};

/// Merges multiple PDF documents into a single document preserving page order.
pub fn merge_documents(docs: &[PdfDocument]) -> Result<PdfDocument> {
    merge_documents_with_options(docs, false)
}

/// Merges multiple PDF documents with optional preservation of bookmarks and structure (FR-07.7).
pub fn merge_documents_with_options(
    docs: &[PdfDocument],
    preserve_bookmarks: bool,
) -> Result<PdfDocument> {
    if docs.is_empty() {
        return Err(PdfError::InvalidStructure(
            "No documents provided to merge".into(),
        ));
    }

    let mut merged = PdfDocument::new();
    let mut page_offset = 0;
    let mut accumulated_bookmarks: Vec<Bookmark> = Vec::new();

    for doc in docs {
        let count = doc.page_count();
        if preserve_bookmarks {
            if let Ok(bms) = get_document_bookmarks(doc) {
                for mut bm in bms {
                    offset_bookmark_pages(&mut bm, page_offset);
                    accumulated_bookmarks.push(bm);
                }
            }
        }

        let indices: Vec<usize> = (0..count).collect();
        insert_pages_from_document(&mut merged, page_offset, doc, &indices)?;

        page_offset += count;
    }

    if preserve_bookmarks && !accumulated_bookmarks.is_empty() {
        let outlines_id = ensure_outlines_root(&mut merged)?;
        let mut total_count: i64 = merged
            .objects
            .get(&outlines_id)
            .and_then(Object::as_dict)
            .and_then(|d| d.get_i64("Count"))
            .unwrap_or(0);
        for bm in &accumulated_bookmarks {
            total_count += insert_bookmark_tree(&mut merged, outlines_id, bm)? as i64;
        }
        if let Some(ol_dict) = merged
            .objects
            .get_mut(&outlines_id)
            .and_then(Object::as_dict_mut)
        {
            ol_dict.insert("Count", total_count);
        }
        merged.mark_dirty(outlines_id);
    }

    Ok(merged)
}

fn ensure_outlines_root(doc: &mut PdfDocument) -> Result<ObjectId> {
    let root_id = doc.root_id;
    let existing = doc
        .objects
        .get(&root_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_ref("Outlines"));
    if let Some(id) = existing {
        return Ok(id);
    }
    let outlines_id = doc.next_object_id();
    let mut ol_dict = PdfDictionary::new();
    ol_dict.insert("Type", PdfName::new("Outlines"));
    ol_dict.insert("Count", 0i64);
    doc.objects.insert(outlines_id, Object::Dictionary(ol_dict));
    if let Some(root_dict) = doc.objects.get_mut(&root_id).and_then(Object::as_dict_mut) {
        root_dict.insert("Outlines", outlines_id);
    }
    doc.mark_dirty(root_id);
    doc.mark_dirty(outlines_id);
    Ok(outlines_id)
}

fn insert_bookmark_tree(
    doc: &mut PdfDocument,
    parent_id: ObjectId,
    bm: &Bookmark,
) -> Result<usize> {
    let page_ids = doc.page_ids();
    let item_id = doc.next_object_id();

    let mut item_dict = PdfDictionary::new();
    item_dict.insert("Title", PdfString::from_str(&bm.title));
    item_dict.insert("Parent", parent_id);
    if let Some(page_idx) = bm.page_index {
        if let Some(&page_id) = page_ids.get(page_idx) {
            item_dict.insert(
                "Dest",
                vec![
                    Object::Reference(page_id),
                    Object::Name(PdfName::new("Fit")),
                ],
            );
        }
    }
    let mut flags: i64 = 0;
    if bm.is_italic {
        flags |= 1;
    }
    if bm.is_bold {
        flags |= 2;
    }
    if flags != 0 {
        item_dict.insert("F", flags);
    }
    if let Some((r, g, b)) = bm.color {
        item_dict.insert(
            "C",
            vec![
                Object::Real(r as f64),
                Object::Real(g as f64),
                Object::Real(b as f64),
            ],
        );
    }

    let prev_last_id = doc
        .objects
        .get_mut(&parent_id)
        .and_then(Object::as_dict_mut)
        .ok_or_else(|| PdfError::InvalidStructure("Expected parent outline dict".into()))
        .map(|parent_dict| {
            let prev = parent_dict.get_ref("Last");
            if prev.is_none() {
                parent_dict.insert("First", item_id);
            }
            parent_dict.insert("Last", item_id);
            prev
        })?;

    if let Some(prev_id) = prev_last_id {
        item_dict.insert("Prev", prev_id);
        if let Some(prev_dict) = doc.objects.get_mut(&prev_id).and_then(Object::as_dict_mut) {
            prev_dict.insert("Next", item_id);
        }
        doc.mark_dirty(prev_id);
    }

    doc.objects.insert(item_id, Object::Dictionary(item_dict));
    doc.mark_dirty(parent_id);
    doc.mark_dirty(item_id);

    let mut descendant_count = 0usize;
    for child in &bm.children {
        descendant_count += insert_bookmark_tree(doc, item_id, child)?;
    }
    if descendant_count > 0 {
        if let Some(item_dict) = doc.objects.get_mut(&item_id).and_then(Object::as_dict_mut) {
            item_dict.insert("Count", descendant_count as i64);
        }
        doc.mark_dirty(item_id);
    }

    Ok(1 + descendant_count)
}

fn offset_bookmark_pages(bm: &mut Bookmark, offset: usize) {
    if let Some(ref mut p) = bm.page_index {
        *p += offset;
    }
    for child in &mut bm.children {
        offset_bookmark_pages(child, offset);
    }
}

/// Splits a document into multiple documents based on slice ranges (start_idx, end_idx inclusive).
pub fn split_document(doc: &PdfDocument, ranges: &[(usize, usize)]) -> Result<Vec<PdfDocument>> {
    let mut results = Vec::new();
    let total_pages = doc.page_count();

    for &(start, end) in ranges {
        if start >= total_pages || end >= total_pages || start > end {
            return Err(PdfError::InvalidStructure(format!(
                "Invalid split range: {}-{} for doc with {} pages",
                start, end, total_pages
            )));
        }

        let page_indices: Vec<usize> = (start..=end).collect();
        let split_doc = extract_pages(doc, &page_indices)?;
        results.push(split_doc);
    }

    Ok(results)
}

/// Splits a document into individual single-page documents (FR-07.5).
pub fn split_document_into_single_pages(doc: &PdfDocument) -> Result<Vec<PdfDocument>> {
    let total_pages = doc.page_count();
    let mut results = Vec::with_capacity(total_pages);
    for idx in 0..total_pages {
        let single_doc = extract_pages(doc, &[idx])?;
        results.push(single_doc);
    }
    Ok(results)
}

/// Splits a document by its top-level bookmarks / chapters (FR-07.4).
pub fn split_document_by_bookmarks(doc: &PdfDocument) -> Result<Vec<(String, PdfDocument)>> {
    let bookmarks = get_document_bookmarks(doc)?;
    let total_pages = doc.page_count();
    if bookmarks.is_empty() || total_pages == 0 {
        return Ok(Vec::new());
    }

    let mut valid_marks: Vec<(String, usize)> = bookmarks
        .into_iter()
        .filter_map(|b| b.page_index.map(|p| (b.title, p.min(total_pages - 1))))
        .collect();

    valid_marks.sort_by_key(|(_, p)| *p);
    valid_marks.dedup_by_key(|(_, p)| *p);

    let mut results = Vec::new();
    for i in 0..valid_marks.len() {
        let (title, start_page) = &valid_marks[i];
        let end_page = if i + 1 < valid_marks.len() {
            valid_marks[i + 1].1.saturating_sub(1)
        } else {
            total_pages - 1
        };

        if start_page <= &end_page {
            let indices: Vec<usize> = (*start_page..=end_page).collect();
            let split_doc = extract_pages(doc, &indices)?;
            results.push((title.clone(), split_doc));
        }
    }

    Ok(results)
}

/// Splits a document into chunks constrained by maximum serialized file size (FR-07.4).
pub fn split_document_by_size(doc: &PdfDocument, max_bytes: usize) -> Result<Vec<PdfDocument>> {
    let total_pages = doc.page_count();
    if total_pages == 0 {
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    let mut current_indices = Vec::new();

    for page_idx in 0..total_pages {
        current_indices.push(page_idx);
        let test_doc = extract_pages(doc, &current_indices)?;
        let size = test_doc.to_bytes().map(|b| b.len()).unwrap_or(0);

        if size > max_bytes && current_indices.len() > 1 {
            // Pop the last page and finalize previous chunk
            current_indices.pop();
            let chunk_doc = extract_pages(doc, &current_indices)?;
            results.push(chunk_doc);
            current_indices = vec![page_idx];
        }
    }

    if !current_indices.is_empty() {
        let chunk_doc = extract_pages(doc, &current_indices)?;
        results.push(chunk_doc);
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::outline::add_bookmark;

    #[test]
    fn test_merge_and_split() {
        let mut doc1 = PdfDocument::new();
        doc1.add_blank_page(612.0, 792.0);
        doc1.add_blank_page(612.0, 792.0);

        let mut doc2 = PdfDocument::new();
        doc2.add_blank_page(595.0, 842.0);

        let merged = merge_documents(&[doc1, doc2]).expect("merge docs");
        assert_eq!(merged.page_count(), 3);

        let splits = split_document(&merged, &[(0, 1), (2, 2)]).expect("split docs");
        assert_eq!(splits.len(), 2);
        assert_eq!(splits[0].page_count(), 2);
        assert_eq!(splits[1].page_count(), 1);

        // Test split into single pages (FR-07.5)
        let single_pages = split_document_into_single_pages(&merged).expect("single pages");
        assert_eq!(single_pages.len(), 3);
        for sp in &single_pages {
            assert_eq!(sp.page_count(), 1);
        }

        // Test merge with bookmarks (FR-07.7)
        let mut b_doc1 = PdfDocument::new();
        b_doc1.add_blank_page(612.0, 792.0);
        add_bookmark(&mut b_doc1, "Chapter 1", 0).expect("bm1");

        let mut b_doc2 = PdfDocument::new();
        b_doc2.add_blank_page(612.0, 792.0);
        b_doc2.add_blank_page(612.0, 792.0);
        add_bookmark(&mut b_doc2, "Chapter 2", 0).expect("bm2");

        let b_merged =
            merge_documents_with_options(&[b_doc1, b_doc2], true).expect("merge with bm");
        assert_eq!(b_merged.page_count(), 3);
        let bms = get_document_bookmarks(&b_merged).expect("get bms");
        assert_eq!(bms.len(), 2);
        assert_eq!(bms[0].title, "Chapter 1");
        assert_eq!(bms[0].page_index, Some(0));
        assert_eq!(bms[1].title, "Chapter 2");
        assert_eq!(bms[1].page_index, Some(1));

        // Test split by bookmarks (FR-07.4)
        let by_bm = split_document_by_bookmarks(&b_merged).expect("split by bm");
        assert_eq!(by_bm.len(), 2);
        assert_eq!(by_bm[0].0, "Chapter 1");
        assert_eq!(by_bm[0].1.page_count(), 1);
        assert_eq!(by_bm[1].0, "Chapter 2");
        assert_eq!(by_bm[1].1.page_count(), 2);
    }

    #[test]
    fn test_merge_and_extract_preserve_resources_boxes_and_rotate() {
        let mut doc1 = PdfDocument::new();
        doc1.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (Hello) Tj ET".to_vec(),
        );
        let p0 = doc1.page_ids()[0];
        let mut font = ravpdf_core::object::PdfDictionary::new();
        font.insert("Type", ravpdf_core::object::PdfName::new("Font"));
        font.insert("Subtype", ravpdf_core::object::PdfName::new("Type1"));
        font.insert("BaseFont", ravpdf_core::object::PdfName::new("Helvetica"));
        let font_id = doc1.next_object_id();
        doc1.objects
            .insert(font_id, ravpdf_core::object::Object::Dictionary(font));
        let mut fonts = ravpdf_core::object::PdfDictionary::new();
        fonts.insert("F1", font_id);
        let mut res = ravpdf_core::object::PdfDictionary::new();
        res.insert("Font", ravpdf_core::object::Object::Dictionary(fonts));
        if let Some(pd) = doc1
            .objects
            .get_mut(&p0)
            .and_then(ravpdf_core::object::Object::as_dict_mut)
        {
            pd.insert("Resources", ravpdf_core::object::Object::Dictionary(res));
            pd.insert("Rotate", 90i64);
            pd.insert(
                "CropBox",
                vec![
                    ravpdf_core::object::Object::Real(10.0),
                    ravpdf_core::object::Object::Real(20.0),
                    ravpdf_core::object::Object::Real(600.0),
                    ravpdf_core::object::Object::Real(780.0),
                ],
            );
        }

        let merged = merge_documents(&[doc1]).expect("merge");
        let mp0 = merged.get_page(0).expect("page 0");
        assert_eq!(mp0.rotate, 90);
        assert_eq!(mp0.crop_box, [10.0, 20.0, 600.0, 780.0]);
        let mp0_dict = merged
            .objects
            .get(&merged.page_ids()[0])
            .unwrap()
            .as_dict()
            .unwrap();
        let mres = mp0_dict.get_dict("Resources").expect("resources preserved");
        let mfont_ref = mres
            .get_dict("Font")
            .expect("font dict")
            .get_ref("F1")
            .expect("remapped F1 ref");
        assert!(
            merged.objects.contains_key(&mfont_ref),
            "indirect font object must be cloned"
        );

        let extracted = extract_pages(&merged, &[0]).expect("extract");
        let ep0 = extracted.get_page(0).expect("extracted page 0");
        assert_eq!(ep0.rotate, 90);
        assert_eq!(ep0.crop_box, [10.0, 20.0, 600.0, 780.0]);
    }

    #[test]
    fn test_merge_preserves_nested_bookmark_hierarchy() {
        let mut doc1 = PdfDocument::new();
        doc1.add_blank_page(612.0, 792.0);
        doc1.add_blank_page(612.0, 792.0);
        let ol1 = ensure_outlines_root(&mut doc1).expect("outlines");
        let mut ch1 = Bookmark::new("Part 1", Some(0));
        ch1.is_bold = true;
        let mut sec1 = Bookmark::new("Section 1.1", Some(1));
        sec1.children
            .push(Bookmark::new("Subsection 1.1.1", Some(1)));
        ch1.children.push(sec1);
        let count1 = insert_bookmark_tree(&mut doc1, ol1, &ch1).expect("insert ch1");
        doc1.objects
            .get_mut(&ol1)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .insert("Count", count1 as i64);

        let mut doc2 = PdfDocument::new();
        doc2.add_blank_page(612.0, 792.0);
        doc2.add_blank_page(612.0, 792.0);
        let ol2 = ensure_outlines_root(&mut doc2).expect("outlines2");
        let mut ch2 = Bookmark::new("Part 2", Some(0));
        ch2.children.push(Bookmark::new("Section 2.1", Some(1)));
        let count2 = insert_bookmark_tree(&mut doc2, ol2, &ch2).expect("insert ch2");
        doc2.objects
            .get_mut(&ol2)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .insert("Count", count2 as i64);

        let merged = merge_documents_with_options(&[doc1, doc2], true).expect("merge");
        let bms = get_document_bookmarks(&merged).expect("bookmarks");
        assert_eq!(bms.len(), 2);
        assert_eq!(bms[0].title, "Part 1");
        assert!(bms[0].is_bold);
        assert_eq!(bms[0].page_index, Some(0));
        assert_eq!(bms[0].children.len(), 1);
        assert_eq!(bms[0].children[0].title, "Section 1.1");
        assert_eq!(bms[0].children[0].page_index, Some(1));
        assert_eq!(bms[0].children[0].children.len(), 1);
        assert_eq!(bms[0].children[0].children[0].title, "Subsection 1.1.1");
        assert_eq!(bms[0].children[0].children[0].page_index, Some(1));

        assert_eq!(bms[1].title, "Part 2");
        assert_eq!(bms[1].page_index, Some(2));
        assert_eq!(bms[1].children.len(), 1);
        assert_eq!(bms[1].children[0].title, "Section 2.1");
        assert_eq!(bms[1].children[0].page_index, Some(3));
    }
}
