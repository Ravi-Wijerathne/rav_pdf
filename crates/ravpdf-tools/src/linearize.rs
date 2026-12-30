//! PDF Linearization (Fast Web View) conforming to ISO 32000-1 Annex F.
//!
//! Traceability:
//! - FR-02.8 (Linearized web-optimized PDFs for fast page-at-a-time web delivery)
//! - FR-25.8 (PDF Optimizer Clean Up: Linearize for fast web view)

use anyhow::{anyhow, Result};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfStream};
use std::collections::{HashSet, VecDeque};
use std::io::Write;

/// Parameters extracted from a Linearized Parameter Dictionary conforming to ISO 32000-1 Annex F.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearizationParams {
    pub file_length: usize,
    pub hint_offset: usize,
    pub hint_length: usize,
    pub first_page_obj_number: u32,
    pub first_page_end_offset: usize,
    pub page_count: usize,
    pub first_page_trailer_offset: usize,
}

/// Checks whether a raw PDF byte buffer is a linearized PDF conforming to ISO 32000-1 Annex F (FR-02.8).
pub fn is_linearized(data: &[u8]) -> bool {
    if data.len() < 64 {
        return false;
    }
    let check_len = data.len().min(1024);
    let header_slice = &data[..check_len];
    if let Ok(s) = std::str::from_utf8(header_slice) {
        s.contains("/Linearized")
    } else {
        header_slice.windows(11).any(|w| w == b"/Linearized")
    }
}

/// Simple big-endian MSB-first bit writer for Annex F hint tables.
struct BitWriter {
    buf: Vec<u8>,
    cur: u8,
    bits_used: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            cur: 0,
            bits_used: 0,
        }
    }

    fn write_bits(&mut self, val: u64, count: u8) {
        for i in (0..count).rev() {
            let bit = ((val >> i) & 1) as u8;
            self.cur = (self.cur << 1) | bit;
            self.bits_used += 1;
            if self.bits_used == 8 {
                self.buf.push(self.cur);
                self.cur = 0;
                self.bits_used = 0;
            }
        }
    }

    fn align_byte(&mut self) {
        if self.bits_used > 0 {
            self.buf.push(self.cur << (8 - self.bits_used));
            self.cur = 0;
            self.bits_used = 0;
        }
    }

    fn into_bytes(mut self) -> Vec<u8> {
        self.align_byte();
        self.buf
    }
}

fn bits_needed(max_val: u64) -> u8 {
    if max_val == 0 {
        0
    } else {
        (64 - max_val.leading_zeros()) as u8
    }
}

/// Encodes ISO 32000-1 Annex F Table F.3/F.4 (Page Offset Hint Table) + Table F.5 header
/// (Shared Object Hint Table) and returns `(hint_bytes, shared_table_offset)`.
fn build_primary_hint_stream(
    page_obj_counts: &[u64],
    page_byte_lengths: &[u64],
    first_page_obj_offset: u64,
    first_page_shared_objs: u32,
) -> (Vec<u8>, usize) {
    let mut bw = BitWriter::new();

    let min_objs = page_obj_counts.iter().copied().min().unwrap_or(0);
    let max_obj_delta = page_obj_counts
        .iter()
        .map(|&v| v.saturating_sub(min_objs))
        .max()
        .unwrap_or(0);
    let obj_delta_bits = bits_needed(max_obj_delta) as u64;

    let min_page_len = page_byte_lengths.iter().copied().min().unwrap_or(0);
    let max_len_delta = page_byte_lengths
        .iter()
        .map(|&v| v.saturating_sub(min_page_len))
        .max()
        .unwrap_or(0);
    let len_delta_bits = bits_needed(max_len_delta) as u64;

    // Table F.3 — Page Offset Hint Table Header (13 items)
    bw.write_bits(min_objs, 32); // Item 1: least number of objects in a page
    bw.write_bits(first_page_obj_offset, 32); // Item 2: location of first page's page object
    bw.write_bits(obj_delta_bits, 16); // Item 3: bits to represent object count delta
    bw.write_bits(min_page_len, 32); // Item 4: least length of a page in bytes
    bw.write_bits(len_delta_bits, 16); // Item 5: bits to represent page length delta
    bw.write_bits(0, 32); // Item 6: least offset to start of content stream
    bw.write_bits(0, 16); // Item 7: bits for content stream offset delta
    bw.write_bits(0, 32); // Item 8: least content stream length
    bw.write_bits(0, 16); // Item 9: bits for content stream length delta
    bw.write_bits(0, 16); // Item 10: bits for number of shared object refs
    bw.write_bits(0, 16); // Item 11: bits for greatest shared object identifier
    bw.write_bits(0, 16); // Item 12: bits for fraction denominator (numerator)
    bw.write_bits(1, 16); // Item 13: shared object position numerator denominator

    // Table F.4 — Page Offset Hint Table Entries
    if obj_delta_bits > 0 {
        for &cnt in page_obj_counts {
            bw.write_bits(cnt.saturating_sub(min_objs), obj_delta_bits as u8);
        }
    }
    if len_delta_bits > 0 {
        for &len in page_byte_lengths {
            bw.write_bits(len.saturating_sub(min_page_len), len_delta_bits as u8);
        }
    }
    bw.align_byte();

    let mut bytes = bw.into_bytes();
    let shared_table_offset = bytes.len();

    // Table F.5 — Shared Object Hint Table Header (7 items, empty shared list fallback)
    let mut sbw = BitWriter::new();
    sbw.write_bits(0, 32); // Item 1: object number of first shared object
    sbw.write_bits(0, 32); // Item 2: location of first shared object
    sbw.write_bits(first_page_shared_objs as u64, 32); // Item 3: number of shared objects in first page
    sbw.write_bits(0, 32); // Item 4: total number of shared objects
    sbw.write_bits(0, 16); // Item 5: bits for greatest number of objects in a shared group
    sbw.write_bits(0, 32); // Item 6: least length of a shared object group
    sbw.write_bits(0, 16); // Item 7: bits for shared object group length delta
    bytes.extend_from_slice(&sbw.into_bytes());

    (bytes, shared_table_offset)
}

/// Recursively collects referenced ObjectIds from an Object.
fn collect_obj_refs(obj: &Object, refs: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => refs.push(*id),
        Object::Array(arr) => {
            for item in arr {
                collect_obj_refs(item, refs);
            }
        }
        Object::Dictionary(dict) => {
            for val in dict.map.values() {
                collect_obj_refs(val, refs);
            }
        }
        Object::Stream(stream) => {
            for val in stream.dict.map.values() {
                collect_obj_refs(val, refs);
            }
        }
        _ => {}
    }
}

/// Collects objects belonging specifically to `page_id`, avoiding other pages.
fn collect_page_object_set(
    doc: &PdfDocument,
    page_id: ObjectId,
    other_pages: &HashSet<ObjectId>,
) -> HashSet<ObjectId> {
    let mut set = HashSet::new();
    set.insert(page_id);
    let mut queue = VecDeque::new();
    queue.push_back(page_id);

    while let Some(curr_id) = queue.pop_front() {
        if let Some(obj) = doc.objects.get(&curr_id) {
            let mut refs = Vec::new();
            collect_obj_refs(obj, &mut refs);
            for r in refs {
                if !other_pages.contains(&r) && r != doc.root_id && set.insert(r) {
                    queue.push_back(r);
                }
            }
        }
    }
    set
}

fn measure_serialized_object(id: ObjectId, obj: &Object) -> usize {
    let mut tmp = Vec::new();
    let _ = write_object_to_bytes(&mut tmp, id, obj);
    tmp.len()
}

/// Linearizes a PDF document conforming to ISO 32000-1 Annex F (FR-02.8, FR-25.8).
///
/// Emits a padded `/Linearized 1.0` dictionary, a binary Annex F Primary Hint Stream
/// containing Table F.3/F.4 Page Offset Hint entries and a Table F.5 Shared Object header,
/// first-page objects + primary xref, remaining objects, and secondary xref/trailer.
pub fn linearize_document(doc: &PdfDocument) -> Result<Vec<u8>> {
    let page_ids = doc.page_ids();
    let page_count = page_ids.len();
    if page_count == 0 {
        return Err(anyhow!("Cannot linearize a document with zero pages"));
    }

    let first_page_id = page_ids[0];
    let other_pages: HashSet<ObjectId> = page_ids[1..].iter().copied().collect();

    // 1. Gather objects needed for the first page (Catalog + Page 0 + transitive refs)
    let mut first_page_objs = HashSet::new();
    first_page_objs.insert(doc.root_id);
    first_page_objs.insert(first_page_id);

    let mut queue = VecDeque::new();
    queue.push_back(doc.root_id);
    queue.push_back(first_page_id);

    while let Some(curr_id) = queue.pop_front() {
        if let Some(obj) = doc.objects.get(&curr_id) {
            let mut refs = Vec::new();
            collect_obj_refs(obj, &mut refs);
            for r in refs {
                if !other_pages.contains(&r) && first_page_objs.insert(r) {
                    queue.push_back(r);
                }
            }
        }
    }

    let remaining_objs: Vec<ObjectId> = doc
        .objects
        .keys()
        .copied()
        .filter(|id| !first_page_objs.contains(id))
        .collect();

    // Compute per-page object counts and byte lengths for Annex F Table F.3/F.4
    let mut page_obj_counts = Vec::with_capacity(page_count);
    let mut page_byte_lengths = Vec::with_capacity(page_count);
    for (idx, &pid) in page_ids.iter().enumerate() {
        let mut others = page_ids.iter().copied().collect::<HashSet<_>>();
        others.remove(&pid);
        let pset = if idx == 0 {
            first_page_objs.clone()
        } else {
            collect_page_object_set(doc, pid, &others)
        };
        let byte_len: usize = pset
            .iter()
            .filter_map(|id| {
                doc.objects
                    .get(id)
                    .map(|o| measure_serialized_object(*id, o))
            })
            .sum();
        page_obj_counts.push(pset.len() as u64);
        page_byte_lengths.push(byte_len as u64);
    }

    let mut output = Vec::new();
    output.write_all(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;

    let lin_dict_id = doc.objects.keys().map(|id| id.number).max().unwrap_or(1) + 1;
    let hint_stream_id = lin_dict_id + 1;

    let dummy_lin_dict = format!(
        "{} 0 obj\n<< /Linearized 1.0 /L 9999999999 /H [ 99999999 99999999 ] /O {} /E 99999999 /N {} /T 99999999 >>\nendobj\n",
        lin_dict_id, first_page_id.number, page_count
    );
    let lin_dict_start = output.len();
    output.write_all(dummy_lin_dict.as_bytes())?;
    let lin_dict_end = output.len();

    // First build placeholder hint stream of exact final length so `first_page_obj_offset` is exact
    let (hint_raw_est, shared_offset) =
        build_primary_hint_stream(&page_obj_counts, &page_byte_lengths, 0, 0);
    let hint_stream_start = output.len();
    let mut hint_dict = PdfDictionary::new();
    hint_dict.insert("S", Object::Integer(shared_offset as i64));
    hint_dict.insert("Length", Object::Integer(hint_raw_est.len() as i64));
    let hint_stream_est = PdfStream::new(hint_dict.clone(), hint_raw_est.clone());
    let mut hint_bytes_est = Vec::new();
    write_object_to_bytes(
        &mut hint_bytes_est,
        ObjectId::new(hint_stream_id, 0),
        &Object::Stream(hint_stream_est),
    )?;
    let hint_slot_start = output.len();
    output.write_all(&hint_bytes_est)?;
    let hint_stream_len = output.len() - hint_stream_start;

    // First page objects & xref tracking (deterministic order)
    let mut sorted_first_objs: Vec<ObjectId> = first_page_objs.into_iter().collect();
    sorted_first_objs.sort_by_key(|id| (id.number, id.generation));

    let mut obj_offsets: std::collections::BTreeMap<ObjectId, usize> =
        std::collections::BTreeMap::new();
    obj_offsets.insert(ObjectId::new(lin_dict_id, 0), lin_dict_start);
    obj_offsets.insert(ObjectId::new(hint_stream_id, 0), hint_stream_start);

    for id in &sorted_first_objs {
        if let Some(obj) = doc.objects.get(id) {
            obj_offsets.insert(*id, output.len());
            write_object_to_bytes(&mut output, *id, obj)?;
        }
    }

    let first_page_end_offset = output.len();
    let first_page_obj_offset = obj_offsets.get(&first_page_id).copied().unwrap_or(0) as u64;

    // Rebuild hint stream with exact `first_page_obj_offset` and patch in-place (exact same byte length)
    let (hint_raw_exact, _) = build_primary_hint_stream(
        &page_obj_counts,
        &page_byte_lengths,
        first_page_obj_offset,
        0,
    );
    let hint_stream_exact = PdfStream::new(hint_dict, hint_raw_exact);
    let mut hint_bytes_exact = Vec::new();
    write_object_to_bytes(
        &mut hint_bytes_exact,
        ObjectId::new(hint_stream_id, 0),
        &Object::Stream(hint_stream_exact),
    )?;
    if hint_bytes_exact.len() == hint_bytes_est.len() {
        output[hint_slot_start..hint_slot_start + hint_bytes_est.len()]
            .copy_from_slice(&hint_bytes_exact);
    }

    // Primary xref table and first-page trailer
    let primary_xref_offset = output.len();
    write_xref_section(&mut output, &obj_offsets, 0, hint_stream_id + 1)?;

    let mut primary_trailer = doc.trailer.clone();
    primary_trailer.insert("Size", Object::Integer((hint_stream_id + 1) as i64));
    primary_trailer.insert("Root", doc.root_id);
    let first_page_trailer_offset = output.len();
    output.write_all(b"trailer\n")?;
    write_dictionary(&mut output, &primary_trailer)?;
    output.write_all(format!("\nstartxref\n{}\n%%EOF\n", primary_xref_offset).as_bytes())?;

    // Remaining objects
    for id in &remaining_objs {
        if let Some(obj) = doc.objects.get(id) {
            obj_offsets.insert(*id, output.len());
            write_object_to_bytes(&mut output, *id, obj)?;
        }
    }

    // Secondary xref table and trailer
    let secondary_xref_offset = output.len();
    write_full_xref(&mut output, &obj_offsets)?;

    let mut final_trailer = doc.trailer.clone();
    let max_obj_num = obj_offsets.keys().map(|id| id.number).max().unwrap_or(0);
    final_trailer.insert("Size", Object::Integer((max_obj_num + 1) as i64));
    final_trailer.insert("Prev", Object::Integer(primary_xref_offset as i64));

    output.write_all(b"trailer\n")?;
    write_dictionary(&mut output, &final_trailer)?;
    output.write_all(format!("\nstartxref\n{}\n%%EOF\n", secondary_xref_offset).as_bytes())?;

    let total_file_length = output.len();

    let slot_len = lin_dict_end - lin_dict_start;
    let exact_base = format!(
        "{} 0 obj\n<< /Linearized 1.0 /L {} /H [ {} {} ] /O {} /E {} /N {} /T {} ",
        lin_dict_id,
        total_file_length,
        hint_stream_start,
        hint_stream_len,
        first_page_id.number,
        first_page_end_offset,
        page_count,
        first_page_trailer_offset
    );
    let suffix = ">>\nendobj\n";
    if exact_base.len() + suffix.len() <= slot_len {
        let padding_needed = slot_len - exact_base.len() - suffix.len();
        let mut padded_dict = exact_base;
        padded_dict.push_str(&" ".repeat(padding_needed));
        padded_dict.push_str(suffix);
        output[lin_dict_start..lin_dict_end].copy_from_slice(padded_dict.as_bytes());
    }

    Ok(output)
}

fn write_object_to_bytes(out: &mut Vec<u8>, id: ObjectId, obj: &Object) -> Result<()> {
    writeln!(out, "{} {} obj", id.number, id.generation)?;
    match obj {
        Object::Stream(stream) => {
            write_dictionary(out, &stream.dict)?;
            out.write_all(b"\nstream\n")?;
            out.write_all(&stream.raw_data)?;
            out.write_all(b"\nendstream\n")?;
        }
        Object::Dictionary(dict) => {
            write_dictionary(out, dict)?;
            out.write_all(b"\n")?;
        }
        other => {
            write_object_val(out, other)?;
            out.write_all(b"\n")?;
        }
    }
    writeln!(out, "endobj")?;
    Ok(())
}

fn write_dictionary(out: &mut Vec<u8>, dict: &PdfDictionary) -> Result<()> {
    out.write_all(b"<< ")?;
    for (k, v) in &dict.map {
        write!(out, "/{} ", k.0)?;
        write_object_val(out, v)?;
        out.write_all(b" ")?;
    }
    out.write_all(b">>")?;
    Ok(())
}

fn write_object_val(out: &mut Vec<u8>, obj: &Object) -> Result<()> {
    match obj {
        Object::Null => out.write_all(b"null")?,
        Object::Boolean(b) => write!(out, "{}", b)?,
        Object::Integer(i) => write!(out, "{}", i)?,
        Object::Real(r) => write!(out, "{:.4}", r)?,
        Object::Name(n) => write!(out, "/{}", n.0)?,
        Object::String(s) => {
            out.write_all(b"(")?;
            for &b in &s.bytes {
                match b {
                    b'\\' => out.write_all(b"\\\\")?,
                    b'(' => out.write_all(b"\\(")?,
                    b')' => out.write_all(b"\\)")?,
                    _ => out.push(b),
                }
            }
            out.write_all(b")")?;
        }
        Object::Reference(id) => write!(out, "{} {} R", id.number, id.generation)?,
        Object::Array(arr) => {
            out.write_all(b"[ ")?;
            for item in arr {
                write_object_val(out, item)?;
                out.write_all(b" ")?;
            }
            out.write_all(b"]")?;
        }
        Object::Dictionary(d) => write_dictionary(out, d)?,
        Object::Stream(_) => {}
    }
    Ok(())
}

fn write_xref_section(
    out: &mut Vec<u8>,
    offsets: &std::collections::BTreeMap<ObjectId, usize>,
    start_num: u32,
    count: u32,
) -> Result<()> {
    writeln!(out, "xref\n{} {}", start_num, count)?;
    for num in start_num..(start_num + count) {
        if num == 0 {
            out.write_all(b"0000000000 65535 f \r\n")?;
        } else {
            let offset = offsets.get(&ObjectId::new(num, 0)).copied().unwrap_or(0);
            write!(out, "{:010} 00000 n \r\n", offset)?;
        }
    }
    Ok(())
}

fn write_full_xref(
    out: &mut Vec<u8>,
    offsets: &std::collections::BTreeMap<ObjectId, usize>,
) -> Result<()> {
    let max_id = offsets.keys().map(|id| id.number).max().unwrap_or(0);
    writeln!(out, "xref\n0 {}", max_id + 1)?;
    out.write_all(b"0000000000 65535 f \r\n")?;
    for num in 1..=max_id {
        let offset = offsets.get(&ObjectId::new(num, 0)).copied().unwrap_or(0);
        write!(out, "{:010} 00000 n \r\n", offset)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linearization_structure_and_detection() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        doc.add_blank_page(612.0, 792.0);

        let raw_bytes = doc.to_bytes().expect("raw bytes");
        assert!(!is_linearized(&raw_bytes));

        let linearized_bytes = linearize_document(&doc).expect("linearize document");
        assert!(is_linearized(&linearized_bytes));

        let prefix = String::from_utf8_lossy(&linearized_bytes[..512]);
        assert!(prefix.contains("/Linearized 1.0"));
        assert!(prefix.contains("/L "));
        assert!(prefix.contains("/H ["));
        assert!(prefix.contains("/N 2"));
        assert!(!prefix.contains("PrimaryPageHintTable"));

        let reloaded = PdfDocument::load_from_bytes(&linearized_bytes).expect("reload linearized");
        assert_eq!(reloaded.page_count(), 2);
    }

    #[test]
    fn test_binary_hint_table_header_and_shared_offset() {
        let (bytes, shared_off) = build_primary_hint_stream(&[3, 5], &[120, 240], 512, 0);
        // Table F.3 header is 33 bytes minimum (264 bits -> 33 bytes)
        assert!(shared_off >= 33);
        assert!(bytes.len() > shared_off);
        // Item 1 (min_objs = 3) in first 32 bits big-endian
        let min_objs = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let first_off = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        assert_eq!(min_objs, 3);
        assert_eq!(first_off, 512);
    }
}
