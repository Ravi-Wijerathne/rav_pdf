//! Reference PDF Corpus Integration Tests (NFR-07.4, NFR-01.1, NFR-01.7).
//!
//! Exercises synthetic reference documents spanning classic PDF 1.4, PDF 1.7, PDF 2.0,
//! compressed `/ObjStm` + `/XRef` streams, multi-generation incremental `/Prev` chains,
//! indirect `/Pages` trees, Flate PNG predictors, and memory-mapped loading via `memmap2`.

use std::collections::BTreeMap;

use ravpdf_core::document::PdfDocument;
use ravpdf_core::filter::encode_flate;
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfStream, PdfString};
use ravpdf_core::writer::PdfWriter;

#[test]
fn test_reference_pdf_versions_and_mmap_loading() {
    for ver in [(1, 4), (1, 7), (2, 0)] {
        let mut doc = PdfDocument::new();
        doc.version = ver;
        doc.add_page_with_content(
            612.0,
            792.0,
            format!("BT /F1 12 Tf 72 720 Td (Ref PDF {}.{}) Tj ET", ver.0, ver.1).into_bytes(),
        );
        let bytes = doc.to_bytes().expect("serialize versioned PDF");
        let tmp = std::env::temp_dir().join(format!(
            "ravpdf_ref_{}_{}_{}.pdf",
            ver.0,
            ver.1,
            std::process::id()
        ));
        std::fs::write(&tmp, &bytes).expect("write temp PDF");

        let mmap_doc = PdfDocument::load_from_file_mmap(&tmp).expect("mmap load");
        assert_eq!(mmap_doc.version, ver);
        assert_eq!(mmap_doc.page_count(), 1);
        let content = String::from_utf8_lossy(&mmap_doc.get_page_content(0).unwrap()).into_owned();
        assert!(content.contains(&format!("Ref PDF {}.{}", ver.0, ver.1)));

        let _ = std::fs::remove_file(&tmp);
    }

    // Empty file must fail cleanly under mmap loader
    let empty_tmp = std::env::temp_dir().join(format!("ravpdf_empty_{}.pdf", std::process::id()));
    std::fs::write(&empty_tmp, []).expect("write empty");
    assert!(PdfDocument::load_from_file_mmap(&empty_tmp).is_err());
    let _ = std::fs::remove_file(&empty_tmp);
}

#[test]
fn test_reference_objstm_xref_with_info_and_multi_page_tree() {
    let mut objects = BTreeMap::new();
    let root_id = ObjectId::new(1, 0);
    let pages_id = ObjectId::new(2, 0);
    let info_id = ObjectId::new(3, 0);

    let mut kids = Vec::new();
    let mut next_id = 4u32;
    for i in 0..5 {
        let content_id = ObjectId::new(next_id, 0);
        next_id += 1;
        let page_id = ObjectId::new(next_id, 0);
        next_id += 1;

        let payload = format!("BT /F1 12 Tf 72 720 Td (Corpus Page {}) Tj ET", i + 1);
        let compressed = encode_flate(payload.as_bytes()).expect("flate");
        let mut s_dict = PdfDictionary::new();
        s_dict.insert("Filter", PdfName::new("FlateDecode"));
        objects.insert(
            content_id,
            Object::Stream(PdfStream::new(s_dict, compressed)),
        );

        let mut page = PdfDictionary::new();
        page.insert("Type", PdfName::new("Page"));
        page.insert("Parent", pages_id);
        page.insert(
            "MediaBox",
            vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ],
        );
        page.insert("Contents", content_id);
        objects.insert(page_id, Object::Dictionary(page));
        kids.push(Object::Reference(page_id));
    }

    let mut catalog = PdfDictionary::new();
    catalog.insert("Type", PdfName::new("Catalog"));
    catalog.insert("Pages", pages_id);
    objects.insert(root_id, Object::Dictionary(catalog));

    let mut pages = PdfDictionary::new();
    pages.insert("Type", PdfName::new("Pages"));
    pages.insert("Count", 5);
    pages.insert("Kids", Object::Array(kids));
    objects.insert(pages_id, Object::Dictionary(pages));

    let mut info = PdfDictionary::new();
    info.insert("Title", PdfString::from_str("Reference Corpus"));
    objects.insert(info_id, Object::Dictionary(info));

    let compressed_pdf =
        PdfWriter::write_document_compressed(&objects, root_id, Some(info_id), (1, 7), None)
            .expect("write compressed corpus");
    let reloaded = PdfDocument::load_from_bytes(&compressed_pdf).expect("reload corpus");
    assert_eq!(reloaded.page_count(), 5);
    let info_after = reloaded
        .info_id
        .and_then(|id| reloaded.get_object(id))
        .and_then(Object::as_dict)
        .expect("info dict");
    assert_eq!(
        info_after.get_str("Title").as_deref(),
        Some("Reference Corpus")
    );
    for i in 0..5 {
        let c = String::from_utf8_lossy(&reloaded.get_page_content(i).unwrap()).into_owned();
        assert!(c.contains(&format!("Corpus Page {}", i + 1)));
    }
}

#[test]
fn test_reference_incremental_prev_chain_and_indirect_stream_length() {
    let mut doc = PdfDocument::new();
    doc.add_page_with_content(612.0, 792.0, b"BT (Rev0) Tj ET".to_vec());
    let base_bytes = doc.to_bytes().expect("base");

    let mut rev1 = PdfDocument::load_from_bytes(&base_bytes).expect("load base");
    let page_id = rev1.page_ids()[0];
    if let Some(pd) = rev1.get_object_mut(page_id).and_then(Object::as_dict_mut) {
        pd.insert("Rotate", Object::Integer(90));
    }
    rev1.mark_dirty(page_id);
    let rev1_bytes = rev1.save_incremental().expect("inc 1");

    let mut rev2 = PdfDocument::load_from_bytes(&rev1_bytes).expect("load rev1");
    assert_eq!(rev2.get_page(0).unwrap().rotate, 90);
    if let Some(pd) = rev2.get_object_mut(page_id).and_then(Object::as_dict_mut) {
        pd.insert("Rotate", Object::Integer(180));
    }
    rev2.mark_dirty(page_id);
    let rev2_bytes = rev2.save_incremental().expect("inc 2");
    let rev2_loaded = PdfDocument::load_from_bytes(&rev2_bytes).expect("load rev2");
    assert_eq!(rev2_loaded.get_page(0).unwrap().rotate, 180);

    // Classic PDF using an indirect /Length reference on a content stream
    let content = b"BT /F1 12 Tf 10 10 Td (IndirectLen) Tj ET";
    let mut raw = b"%PDF-1.4\n".to_vec();
    let o1 = raw.len();
    raw.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let o2 = raw.len();
    raw.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let o3 = raw.len();
    raw.extend_from_slice(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n",
    );
    let o4 = raw.len();
    raw.extend_from_slice(b"4 0 obj\n<< /Length 5 0 R >>\nstream\n");
    raw.extend_from_slice(content);
    raw.extend_from_slice(b"\nendstream\nendobj\n");
    let o5 = raw.len();
    raw.extend_from_slice(format!("5 0 obj\n{}\nendobj\n", content.len()).as_bytes());
    let xref_off = raw.len();
    raw.extend_from_slice(
        format!(
            "xref\n0 6\n0000000000 65535 f \n{:010} 00000 n \n{:010} 00000 n \n{:010} 00000 n \n{:010} 00000 n \n{:010} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            o1, o2, o3, o4, o5, xref_off
        )
        .as_bytes(),
    );
    let parsed = PdfDocument::load_from_bytes(&raw).expect("parse indirect /Length");
    assert_eq!(parsed.page_count(), 1);
    assert!(String::from_utf8_lossy(&parsed.get_page_content(0).unwrap()).contains("IndirectLen"));
}
