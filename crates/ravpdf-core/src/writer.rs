//! PDF Serializer and Writer conforming to ISO 32000-1 Section 7.5.
//!
//! Traceability: FR-02.1, FR-02.3, DR-02.5, DR-02.6, NFR-03.4.

use crate::error::Result;
use crate::object::{Object, ObjectId, PdfDictionary, PdfStream, PdfString};
use std::collections::BTreeMap;
use std::io::Write;

pub struct PdfWriter {
    buffer: Vec<u8>,
}

impl Default for PdfWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfWriter {
    pub fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    pub fn buffer(&self) -> &[u8] {
        &self.buffer
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buffer
    }

    /// Serializes an entire PDF document from its indirect objects, root catalog ID, and trailer.
    pub fn write_document(
        objects: &BTreeMap<ObjectId, Object>,
        root_id: ObjectId,
        info_id: Option<ObjectId>,
    ) -> Result<Vec<u8>> {
        Self::write_document_with_trailer(objects, root_id, info_id, None)
    }

    /// Serializes a complete PDF document, preserving `/Encrypt` and `/ID` from `trailer` if present.
    pub fn write_document_with_trailer(
        objects: &BTreeMap<ObjectId, Object>,
        root_id: ObjectId,
        info_id: Option<ObjectId>,
        trailer: Option<&PdfDictionary>,
    ) -> Result<Vec<u8>> {
        Self::write_document_with_version_and_trailer(objects, root_id, info_id, (1, 7), trailer)
    }

    /// Serializes a complete PDF document with the specified `(major, minor)` version header
    /// (clamped to valid PDF 1.0–2.0), preserving `/Encrypt` and `/ID` from `trailer` if present.
    pub fn write_document_with_version_and_trailer(
        objects: &BTreeMap<ObjectId, Object>,
        root_id: ObjectId,
        info_id: Option<ObjectId>,
        version: (u8, u8),
        trailer: Option<&PdfDictionary>,
    ) -> Result<Vec<u8>> {
        let mut writer = PdfWriter::new();

        // 1. Header (ISO 32000-1 Section 7.5.2 / ISO 32000-2 Section 7.5.2)
        let (major, minor) = Self::clamp_pdf_version(version);
        let header = format!("%PDF-{}.{}\n", major, minor);
        writer.buffer.extend_from_slice(header.as_bytes());
        // 4 binary characters > 127 to ensure binary file handling
        writer.buffer.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

        let mut xref_offsets: BTreeMap<u32, (usize, u16)> = BTreeMap::new();

        // 2. Body - serialize indirect objects sorted by object number
        for (id, obj) in objects {
            let offset = writer.buffer.len();
            xref_offsets.insert(id.number, (offset, id.generation));

            let header = format!("{} {} obj\n", id.number, id.generation);
            writer.buffer.extend_from_slice(header.as_bytes());

            Self::write_object(&mut writer.buffer, obj)?;

            writer.buffer.extend_from_slice(b"\nendobj\n");
        }

        // 3. Cross-Reference Table (ISO 32000-1 Section 7.5.4)
        let xref_start_offset = writer.buffer.len();
        let max_id = xref_offsets.keys().copied().max().unwrap_or(0);
        let total_size = max_id.checked_add(1).ok_or_else(|| {
            crate::error::PdfError::InvalidStructure("Object ID overflow in xref table".into())
        })?;

        writer.buffer.extend_from_slice(b"xref\n");
        let section_header = format!("0 {}\n", total_size);
        writer.buffer.extend_from_slice(section_header.as_bytes());

        // Entry 0 is always free with generation 65535
        writer.buffer.extend_from_slice(b"0000000000 65535 f \n");

        for num in 1..=max_id {
            if let Some(&(offset, gen)) = xref_offsets.get(&num) {
                let entry = format!("{:010} {:05} n \n", offset, gen);
                writer.buffer.extend_from_slice(entry.as_bytes());
            } else {
                writer.buffer.extend_from_slice(b"0000000000 65535 f \n");
            }
        }

        // 4. Trailer Dictionary (ISO 32000-1 Section 7.5.5)
        let mut trailer_dict = PdfDictionary::new();
        trailer_dict.insert("Size", total_size as i64);
        trailer_dict.insert("Root", root_id);
        if let Some(info) = info_id {
            trailer_dict.insert("Info", info);
        }
        if let Some(orig_trailer) = trailer {
            if let Some(enc) = orig_trailer.get("Encrypt") {
                trailer_dict.insert("Encrypt", enc.clone());
            }
            if let Some(id_val) = orig_trailer.get("ID") {
                trailer_dict.insert("ID", id_val.clone());
            }
        }
        if !trailer_dict.contains_key("ID") {
            let doc_id = Self::generate_document_id((writer.buffer.len() as u64) ^ (max_id as u64));
            trailer_dict.insert(
                "ID",
                vec![Object::String(doc_id.clone()), Object::String(doc_id)],
            );
        }

        writer.buffer.extend_from_slice(b"trailer\n");
        Self::write_dictionary(&mut writer.buffer, &trailer_dict)?;

        // 5. startxref and EOF
        let footer = format!("\nstartxref\n{}\n%%EOF\n", xref_start_offset);
        writer.buffer.extend_from_slice(footer.as_bytes());

        Ok(writer.into_bytes())
    }

    fn clamp_pdf_version(version: (u8, u8)) -> (u8, u8) {
        match version {
            (0, _) => (1, 0),
            (1, minor) => (1, minor.min(7)),
            (2, _) => (2, 0),
            _ => (2, 0),
        }
    }

    fn min_byte_width(max_val: u64) -> usize {
        if max_val <= 0xFF {
            1
        } else if max_val <= 0xFFFF {
            2
        } else if max_val <= 0xFF_FFFF {
            3
        } else if max_val <= 0xFFFF_FFFF {
            4
        } else {
            8
        }
    }

    fn push_be_uint(buf: &mut Vec<u8>, val: u64, width: usize) {
        let be = val.to_be_bytes();
        buf.extend_from_slice(&be[8 - width..]);
    }

    /// Serializes a complete PDF 1.5+ document using compressed Object Streams (`/ObjStm`)
    /// and a Flate-compressed Cross-Reference Stream (`/XRef`) per ISO 32000-1 §§7.5.7–7.5.8 (FR-25.11).
    ///
    /// Encrypted documents safely fall back to classic serialization because `/Encrypt` and
    /// unencrypted object streams cannot be mixed under ISO 32000-1 §7.5.7.
    pub fn write_document_compressed(
        objects: &BTreeMap<ObjectId, Object>,
        root_id: ObjectId,
        info_id: Option<ObjectId>,
        version: (u8, u8),
        trailer: Option<&PdfDictionary>,
    ) -> Result<Vec<u8>> {
        if trailer.is_some_and(|t| t.contains_key("Encrypt")) {
            return Self::write_document_with_version_and_trailer(
                objects, root_id, info_id, version, trailer,
            );
        }

        let (mut major, mut minor) = Self::clamp_pdf_version(version);
        if major == 1 && minor < 5 {
            major = 1;
            minor = 5;
        }

        let mut writer = PdfWriter::new();
        let header = format!("%PDF-{}.{}\n", major, minor);
        writer.buffer.extend_from_slice(header.as_bytes());
        writer.buffer.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

        // Entry state: (type: 0=free, 1=uncompressed offset, 2=compressed container num; f1, f2)
        let mut entries: BTreeMap<u32, (u8, u64, u64)> = BTreeMap::new();
        let mut packable: Vec<(ObjectId, &Object)> = Vec::new();
        let mut next_obj_num = objects
            .keys()
            .map(|id| id.number)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| {
                crate::error::PdfError::InvalidStructure("Object ID overflow in writer".into())
            })?;

        // 1. Write uncompressed objects (streams, catalog root, non-zero generations)
        for (id, obj) in objects {
            let can_pack =
                id.generation == 0 && *id != root_id && !matches!(obj, Object::Stream(_));
            if can_pack {
                packable.push((*id, obj));
                continue;
            }
            let offset = writer.buffer.len();
            entries.insert(id.number, (1, offset as u64, id.generation as u64));
            let obj_hdr = format!("{} {} obj\n", id.number, id.generation);
            writer.buffer.extend_from_slice(obj_hdr.as_bytes());
            Self::write_object(&mut writer.buffer, obj)?;
            writer.buffer.extend_from_slice(b"\nendobj\n");
        }

        // 2. Pack eligible objects into /ObjStm chunks (up to 100 objects per stream)
        const MAX_PER_OBJSTM: usize = 100;
        for chunk in packable.chunks(MAX_PER_OBJSTM) {
            let container_num = next_obj_num;
            next_obj_num = next_obj_num.checked_add(1).ok_or_else(|| {
                crate::error::PdfError::InvalidStructure("Object ID overflow in /ObjStm".into())
            })?;

            let mut header_buf = Vec::new();
            let mut body_buf = Vec::new();
            for (idx, (id, obj)) in chunk.iter().enumerate() {
                let rel_offset = body_buf.len();
                write!(header_buf, "{} {} ", id.number, rel_offset)?;
                Self::write_object(&mut body_buf, obj)?;
                body_buf.push(b'\n');
                entries.insert(id.number, (2, container_num as u64, idx as u64));
            }

            let first = header_buf.len();
            header_buf.extend_from_slice(&body_buf);
            let compressed = crate::filter::encode_flate(&header_buf)?;

            let mut stm_dict = PdfDictionary::new();
            stm_dict.insert("Type", crate::object::PdfName::new("ObjStm"));
            stm_dict.insert("N", chunk.len() as i64);
            stm_dict.insert("First", first as i64);
            stm_dict.insert("Filter", crate::object::PdfName::new("FlateDecode"));
            let objstm = PdfStream::new(stm_dict, compressed);

            let offset = writer.buffer.len();
            entries.insert(container_num, (1, offset as u64, 0));
            let obj_hdr = format!("{} 0 obj\n", container_num);
            writer.buffer.extend_from_slice(obj_hdr.as_bytes());
            Self::write_stream(&mut writer.buffer, &objstm)?;
            writer.buffer.extend_from_slice(b"\nendobj\n");
        }

        // 3. Build Cross-Reference Stream (/Type /XRef) as final indirect object
        let xref_obj_num = next_obj_num;
        let total_size = xref_obj_num.checked_add(1).ok_or_else(|| {
            crate::error::PdfError::InvalidStructure("Object ID overflow in /XRef".into())
        })?;
        let xref_offset = writer.buffer.len();
        entries.insert(xref_obj_num, (1, xref_offset as u64, 0));

        let max_f1 = entries.values().map(|e| e.1).max().unwrap_or(0);
        let max_f2 = entries.values().map(|e| e.2).max().unwrap_or(0).max(65535);
        let w1 = Self::min_byte_width(max_f1);
        let w2 = Self::min_byte_width(max_f2);

        let mut xref_raw = Vec::with_capacity((total_size as usize) * (1 + w1 + w2));
        // Object 0: free entry
        xref_raw.push(0);
        Self::push_be_uint(&mut xref_raw, 0, w1);
        Self::push_be_uint(&mut xref_raw, 65535, w2);
        for num in 1..total_size {
            if let Some(&(ty, f1, f2)) = entries.get(&num) {
                xref_raw.push(ty);
                Self::push_be_uint(&mut xref_raw, f1, w1);
                Self::push_be_uint(&mut xref_raw, f2, w2);
            } else {
                xref_raw.push(0);
                Self::push_be_uint(&mut xref_raw, 0, w1);
                Self::push_be_uint(&mut xref_raw, 65535, w2);
            }
        }
        let xref_compressed = crate::filter::encode_flate(&xref_raw)?;

        let mut xref_dict = PdfDictionary::new();
        xref_dict.insert("Type", crate::object::PdfName::new("XRef"));
        xref_dict.insert("Size", total_size as i64);
        xref_dict.insert(
            "W",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(w1 as i64),
                Object::Integer(w2 as i64),
            ]),
        );
        xref_dict.insert("Root", root_id);
        if let Some(info) = info_id {
            xref_dict.insert("Info", info);
        }
        if let Some(orig_trailer) = trailer {
            if let Some(id_val) = orig_trailer.get("ID") {
                xref_dict.insert("ID", id_val.clone());
            }
        }
        if !xref_dict.contains_key("ID") {
            let doc_id =
                Self::generate_document_id((writer.buffer.len() as u64) ^ (total_size as u64));
            xref_dict.insert(
                "ID",
                vec![Object::String(doc_id.clone()), Object::String(doc_id)],
            );
        }
        xref_dict.insert("Filter", crate::object::PdfName::new("FlateDecode"));
        let xref_stream = PdfStream::new(xref_dict, xref_compressed);

        let obj_hdr = format!("{} 0 obj\n", xref_obj_num);
        writer.buffer.extend_from_slice(obj_hdr.as_bytes());
        Self::write_stream(&mut writer.buffer, &xref_stream)?;
        writer.buffer.extend_from_slice(b"\nendobj\n");

        let footer = format!("startxref\n{}\n%%EOF\n", xref_offset);
        writer.buffer.extend_from_slice(footer.as_bytes());

        Ok(writer.into_bytes())
    }

    fn generate_document_id(salt: u64) -> PdfString {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id() as u64;

        let mix = |mut x: u64| -> u64 {
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };

        let part_a = mix((now.as_nanos() as u64) ^ salt ^ pid.rotate_left(17));
        let part_b = mix(now.as_secs().rotate_left(23)
            ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ salt.rotate_left(31));

        let mut id = [0u8; 16];
        id[..8].copy_from_slice(&part_a.to_le_bytes());
        id[8..].copy_from_slice(&part_b.to_le_bytes());
        PdfString::from_hex(id.to_vec())
    }

    /// Appends an incremental update to `original_bytes` conforming to ISO 32000-1 Section 7.5.6.
    ///
    /// Preserves all original bytes without altering a single byte.
    /// Serializes modified/new indirect objects, outputs subsection-clustered xref tables,
    /// chains the trailer dictionary via `/Prev <prev_startxref>`, and retains `/Root`, `/Info`,
    /// `/Encrypt`, and persistent document `/ID[0]`.
    pub fn write_incremental_update(
        original_bytes: &[u8],
        modified_objects: &[(ObjectId, Object)],
        prev_startxref: usize,
        trailer: &PdfDictionary,
    ) -> Result<Vec<u8>> {
        if original_bytes.is_empty() {
            return Err(crate::error::PdfError::InvalidStructure(
                "Original bytes cannot be empty for incremental update".into(),
            ));
        }

        let parser = crate::parser::Parser::new(original_bytes);
        let effective_prev_startxref = if prev_startxref == 0 {
            parser.find_startxref()?
        } else {
            prev_startxref
        };

        // Extract previous trailer to carry over keys
        let (_, prev_trailer) = parser.parse_xref_and_trailer(effective_prev_startxref)?;

        let mut buffer = original_bytes.to_vec();

        // Ensure newline separation
        if !buffer.ends_with(b"\n") && !buffer.ends_with(b"\r") {
            buffer.push(b'\n');
        }

        // Serialize modified indirect objects
        let mut xref_offsets: BTreeMap<u32, (usize, u16)> = BTreeMap::new();
        for (id, obj) in modified_objects {
            let offset = buffer.len();
            xref_offsets.insert(id.number, (offset, id.generation));

            let header = format!("{} {} obj\n", id.number, id.generation);
            buffer.extend_from_slice(header.as_bytes());

            Self::write_object(&mut buffer, obj)?;
            buffer.extend_from_slice(b"\nendobj\n");
        }

        // Write incremental xref table with contiguous subsections
        let xref_start_offset = buffer.len();
        buffer.extend_from_slice(b"xref\n");

        if !xref_offsets.is_empty() {
            let keys: Vec<u32> = xref_offsets.keys().copied().collect();
            let mut i = 0;
            while i < keys.len() {
                let start_num = keys[i];
                let mut run_len = 1;
                while i + run_len < keys.len()
                    && start_num.checked_add(run_len as u32) == Some(keys[i + run_len])
                {
                    run_len += 1;
                }

                let sub_header = format!("{} {}\n", start_num, run_len);
                buffer.extend_from_slice(sub_header.as_bytes());

                for &num in &keys[i..i + run_len] {
                    let &(offset, gen) = &xref_offsets[&num];
                    let entry = format!("{:010} {:05} n \n", offset, gen);
                    buffer.extend_from_slice(entry.as_bytes());
                }

                i += run_len;
            }
        }

        // Synthesize incremental trailer
        let prev_size = prev_trailer.get_i64("Size").unwrap_or(0);
        let max_mod_id = xref_offsets.keys().copied().max().unwrap_or(0);
        let min_new_size = max_mod_id.checked_add(1).map(i64::from).ok_or_else(|| {
            crate::error::PdfError::InvalidStructure(
                "Object ID overflow in incremental xref table".into(),
            )
        })?;
        let explicit_size = trailer.get_i64("Size").unwrap_or(0);
        let new_size = prev_size.max(explicit_size).max(min_new_size);

        let mut trailer_dict = PdfDictionary::new();
        trailer_dict.insert("Size", new_size);
        trailer_dict.insert("Prev", effective_prev_startxref as i64);

        // Carry over /Root or check modified_objects / trailer
        if let Some(root_obj) = trailer.get("Root") {
            trailer_dict.insert("Root", root_obj.clone());
        } else if let Some(cat_id) = modified_objects.iter().find_map(|(id, obj)| {
            if let Object::Dictionary(d) = obj {
                if d.get_name("Type") == Some("Catalog") {
                    return Some(*id);
                }
            }
            None
        }) {
            trailer_dict.insert("Root", cat_id);
        } else if let Some(root_obj) = prev_trailer.get("Root") {
            trailer_dict.insert("Root", root_obj.clone());
        }

        // Carry over /Info
        if let Some(info_obj) = trailer.get("Info") {
            trailer_dict.insert("Info", info_obj.clone());
        } else if let Some(info_obj) = prev_trailer.get("Info") {
            trailer_dict.insert("Info", info_obj.clone());
        }

        // Carry over /Encrypt
        if let Some(encrypt_obj) = trailer.get("Encrypt") {
            trailer_dict.insert("Encrypt", encrypt_obj.clone());
        } else if let Some(encrypt_obj) = prev_trailer.get("Encrypt") {
            trailer_dict.insert("Encrypt", encrypt_obj.clone());
        }

        // Retain permanent ID[0], generate new non-constant ID[1]
        let new_instance_id =
            Self::generate_document_id((buffer.len() as u64) ^ (max_mod_id as u64));

        let permanent_id = if let Some(id_arr) = trailer
            .get_array("ID")
            .or_else(|| prev_trailer.get_array("ID"))
        {
            id_arr
                .first()
                .cloned()
                .unwrap_or_else(|| Object::String(new_instance_id.clone()))
        } else {
            Object::String(new_instance_id.clone())
        };

        trailer_dict.insert("ID", vec![permanent_id, Object::String(new_instance_id)]);

        // Copy any additional keys from trailer or prev_trailer
        for (k, v) in trailer.map.iter() {
            if !trailer_dict.map.contains_key(k) {
                trailer_dict.map.insert(k.clone(), v.clone());
            }
        }

        buffer.extend_from_slice(b"trailer\n");
        Self::write_dictionary(&mut buffer, &trailer_dict)?;

        let footer = format!("\nstartxref\n{}\n%%EOF\n", xref_start_offset);
        buffer.extend_from_slice(footer.as_bytes());

        Ok(buffer)
    }

    /// Serializes an individual Object into target buffer.
    pub fn write_object(buf: &mut Vec<u8>, obj: &Object) -> Result<()> {
        match obj {
            Object::Null => {
                buf.extend_from_slice(b"null");
            }
            Object::Boolean(b) => {
                if *b {
                    buf.extend_from_slice(b"true");
                } else {
                    buf.extend_from_slice(b"false");
                }
            }
            Object::Integer(i) => {
                write!(buf, "{}", i)?;
            }
            Object::Real(r) => {
                if r.fract() == 0.0 {
                    write!(buf, "{:.1}", r)?;
                } else {
                    write!(buf, "{:.4}", r)?;
                }
            }
            Object::Name(name) => {
                buf.push(b'/');
                Self::write_escaped_name(buf, name.as_str());
            }
            Object::String(s) => {
                if s.is_hex {
                    buf.push(b'<');
                    for &byte in &s.bytes {
                        write!(buf, "{:02X}", byte)?;
                    }
                    buf.push(b'>');
                } else {
                    buf.push(b'(');
                    for &b in &s.bytes {
                        match b {
                            b'(' => buf.extend_from_slice(b"\\("),
                            b')' => buf.extend_from_slice(b"\\)"),
                            b'\\' => buf.extend_from_slice(b"\\\\"),
                            b'\r' => buf.extend_from_slice(b"\\r"),
                            b'\n' => buf.extend_from_slice(b"\\n"),
                            b'\t' => buf.extend_from_slice(b"\\t"),
                            _ => buf.push(b),
                        }
                    }
                    buf.push(b')');
                }
            }
            Object::Array(arr) => {
                buf.push(b'[');
                for (i, item) in arr.iter().enumerate() {
                    if i > 0 {
                        buf.push(b' ');
                    }
                    Self::write_object(buf, item)?;
                }
                buf.push(b']');
            }
            Object::Dictionary(dict) => {
                Self::write_dictionary(buf, dict)?;
            }
            Object::Stream(stream) => {
                Self::write_stream(buf, stream)?;
            }
            Object::Reference(id) => {
                write!(buf, "{} {} R", id.number, id.generation)?;
            }
        }
        Ok(())
    }

    pub fn write_dictionary(buf: &mut Vec<u8>, dict: &PdfDictionary) -> Result<()> {
        buf.extend_from_slice(b"<<\n");
        for (key, val) in &dict.map {
            buf.extend_from_slice(b"  /");
            Self::write_escaped_name(buf, key.as_str());
            buf.push(b' ');
            Self::write_object(buf, val)?;
            buf.push(b'\n');
        }
        buf.extend_from_slice(b">>");
        Ok(())
    }

    pub fn write_stream(buf: &mut Vec<u8>, stream: &PdfStream) -> Result<()> {
        // Ensure /Length is updated
        let mut dict = stream.dict.clone();
        dict.insert("Length", stream.raw_data.len() as i64);

        Self::write_dictionary(buf, &dict)?;
        buf.extend_from_slice(b"\nstream\n");
        buf.extend_from_slice(&stream.raw_data);
        buf.extend_from_slice(b"\nendstream");
        Ok(())
    }

    fn write_escaped_name(buf: &mut Vec<u8>, name: &str) {
        for &b in name.as_bytes() {
            if b.is_ascii_graphic() && !crate::lexer::is_pdf_delimiter(b) && b != b'#' {
                buf.push(b);
            } else {
                write!(buf, "#{:02X}", b).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::PdfName;

    #[test]
    fn test_write_and_parse_roundtrip() {
        let mut objects = BTreeMap::new();
        let root_id = ObjectId::new(1, 0);
        let pages_id = ObjectId::new(2, 0);

        let mut catalog = PdfDictionary::new();
        catalog.insert("Type", PdfName::new("Catalog"));
        catalog.insert("Pages", pages_id);
        objects.insert(root_id, Object::Dictionary(catalog));

        let mut pages = PdfDictionary::new();
        pages.insert("Type", PdfName::new("Pages"));
        pages.insert("Count", 0);
        pages.insert("Kids", vec![]);
        objects.insert(pages_id, Object::Dictionary(pages));

        let pdf_bytes = PdfWriter::write_document(&objects, root_id, None).expect("write doc");
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        assert!(pdf_bytes.ends_with(b"%%EOF\n"));

        // Validate that parser reads it back
        let parser = crate::parser::Parser::new(&pdf_bytes);
        let startxref = parser.find_startxref().expect("find startxref");
        let (xref_map, trailer) = parser
            .parse_xref_and_trailer(startxref)
            .expect("parse xref");

        assert_eq!(trailer.get_ref("Root"), Some(root_id));
        assert!(xref_map.contains_key(&root_id));
        assert!(xref_map.contains_key(&pages_id));
    }

    #[test]
    fn test_incremental_save_preserves_exact_bytes_and_parses() {
        // 1. Create base document
        let mut objects = BTreeMap::new();
        let root_id = ObjectId::new(1, 0);
        let pages_id = ObjectId::new(2, 0);

        let mut catalog = PdfDictionary::new();
        catalog.insert("Type", PdfName::new("Catalog"));
        catalog.insert("Pages", pages_id);
        objects.insert(root_id, Object::Dictionary(catalog));

        let mut pages = PdfDictionary::new();
        pages.insert("Type", PdfName::new("Pages"));
        pages.insert("Count", 0);
        pages.insert("Kids", vec![]);
        objects.insert(pages_id, Object::Dictionary(pages.clone()));

        let base_bytes = PdfWriter::write_document(&objects, root_id, None).expect("write base");
        let base_len = base_bytes.len();

        let parser = crate::parser::Parser::new(&base_bytes);
        let base_startxref = parser.find_startxref().expect("base startxref");

        // 2. Perform incremental update: modify pages dictionary (Count = 1)
        let mut updated_pages = pages.clone();
        updated_pages.insert("Count", 1);
        let modified = vec![(pages_id, Object::Dictionary(updated_pages))];

        let trailer = PdfDictionary::new();
        let inc_bytes =
            PdfWriter::write_incremental_update(&base_bytes, &modified, base_startxref, &trailer)
                .expect("write incremental");

        // 3. Verify byte-level invariance
        assert!(inc_bytes.len() > base_len);
        assert_eq!(&inc_bytes[..base_len], &base_bytes[..]);

        // 4. Verify incremental parser reading
        let inc_parser = crate::parser::Parser::new(&inc_bytes);
        let new_startxref = inc_parser.find_startxref().expect("new startxref");
        assert!(new_startxref >= base_len);

        let (xref_map, inc_trailer) = inc_parser
            .parse_xref_and_trailer(new_startxref)
            .expect("parse inc xref");
        assert_eq!(inc_trailer.get_i64("Prev"), Some(base_startxref as i64));
        assert_eq!(inc_trailer.get_ref("Root"), Some(root_id));
        assert!(xref_map.contains_key(&root_id));
        assert!(xref_map.contains_key(&pages_id));

        // Verify modified object resolved
        let offset = xref_map[&pages_id]
            .offset()
            .expect("pages uncompressed offset");
        let (_, obj) = inc_parser
            .parse_indirect_object_at(offset)
            .expect("parse pages");
        let pages_dict = obj.as_dict().expect("pages dict");
        assert_eq!(pages_dict.get_i64("Count"), Some(1));
    }

    #[test]
    fn test_write_document_with_version_and_unique_id() {
        let mut objects = BTreeMap::new();
        let root_id = ObjectId::new(1, 0);
        let mut catalog = PdfDictionary::new();
        catalog.insert("Type", PdfName::new("Catalog"));
        objects.insert(root_id, Object::Dictionary(catalog));

        let pdf_20 = PdfWriter::write_document_with_version_and_trailer(
            &objects,
            root_id,
            None,
            (2, 0),
            None,
        )
        .expect("write PDF 2.0");
        assert!(pdf_20.starts_with(b"%PDF-2.0\n"));

        let pdf_clamped = PdfWriter::write_document_with_version_and_trailer(
            &objects,
            root_id,
            None,
            (9, 9),
            None,
        )
        .expect("write clamped PDF");
        assert!(pdf_clamped.starts_with(b"%PDF-2.0\n"));

        let pdf_low = PdfWriter::write_document_with_version_and_trailer(
            &objects,
            root_id,
            None,
            (0, 5),
            None,
        )
        .expect("write low clamped PDF");
        assert!(pdf_low.starts_with(b"%PDF-1.0\n"));

        let p1 = crate::parser::Parser::new(&pdf_20);
        let (_, t1) = p1
            .parse_xref_and_trailer(p1.find_startxref().unwrap())
            .unwrap();
        let p2 = crate::parser::Parser::new(&pdf_clamped);
        let (_, t2) = p2
            .parse_xref_and_trailer(p2.find_startxref().unwrap())
            .unwrap();
        assert_ne!(t1.get("ID"), t2.get("ID"));
    }

    #[test]
    fn test_write_document_compressed_objstm_and_xref_roundtrip() {
        let mut objects = BTreeMap::new();
        let root_id = ObjectId::new(1, 0);
        let pages_id = ObjectId::new(2, 0);
        let page_id = ObjectId::new(3, 0);
        let content_id = ObjectId::new(4, 0);

        let mut catalog = PdfDictionary::new();
        catalog.insert("Type", PdfName::new("Catalog"));
        catalog.insert("Pages", pages_id);
        objects.insert(root_id, Object::Dictionary(catalog));

        let mut pages = PdfDictionary::new();
        pages.insert("Type", PdfName::new("Pages"));
        pages.insert("Count", 1);
        pages.insert("Kids", vec![Object::Reference(page_id)]);
        objects.insert(pages_id, Object::Dictionary(pages));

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

        let stream = PdfStream::with_plain_data(
            PdfDictionary::new(),
            b"BT /F1 12 Tf 72 720 Td (ObjStm OK) Tj ET".to_vec(),
        );
        objects.insert(content_id, Object::Stream(stream));

        let pdf_bytes = PdfWriter::write_document_compressed(&objects, root_id, None, (1, 7), None)
            .expect("write compressed");
        assert!(pdf_bytes.starts_with(b"%PDF-1.7\n"));
        let raw = String::from_utf8_lossy(&pdf_bytes);
        assert!(raw.contains("/ObjStm"));
        assert!(raw.contains("/XRef"));

        let reloaded = crate::document::PdfDocument::load_from_bytes(&pdf_bytes)
            .expect("reload compressed pdf");
        assert_eq!(reloaded.page_count(), 1);
        let text_bytes = reloaded.get_page_content(0).expect("page content");
        assert!(String::from_utf8_lossy(&text_bytes).contains("ObjStm OK"));
    }
}
