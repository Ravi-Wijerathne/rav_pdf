//! Standards Compliance Engine (PDF/A, PDF/X, PDF/E, PDF/A+PDF/UA) conforming to ISO 19005, ISO 15930, ISO 24517, and ISO 14289.
//!
//! Traceability:
//! - FR-22.1: Convert existing PDFs to PDF/A formats (1a, 1b, 2a, 2b, 2u, 3a, 3b, 4).
//! - FR-22.2: Convert existing PDFs to PDF/X formats (1a, 3, 4, 5).
//! - FR-22.3: Convert existing PDFs to PDF/E-1 (Engineering) format.
//! - FR-22.4: Validate documents against all supported standards and generate conformance reports.
//! - FR-22.5: Automatic compliance fixups (convert color spaces, strip JavaScript, flatten transparency, set TrimBox, ensure Level A tagging, embed output intents).
//! - FR-22.6: Embed required ISO XMP metadata schemas with valid XML escaping and UTC timestamps.
//! - FR-22.7: Combined PDF/A + PDF/UA dual-compliance conversion and validation.

use anyhow::{anyhow, Result};
use chrono::{SecondsFormat, Utc};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use ravpdf_core::document::PdfDocument;
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfStream};
use serde::{Deserialize, Serialize};

use crate::accessibility::{audit_accessibility, remediate_all_automatic};
use crate::color_management::{convert_document_colors, embed_output_intent, StandardIccProfile};
use crate::metadata::get_document_info;
use crate::print_production::{flatten_document_transparency, TransparencyFlattenConfig};

/// Target international standard format (FR-22.1, FR-22.2, FR-22.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StandardFormat {
    /// ISO 19005-1:2005 Level A Archival Preservation with full tagging (PDF 1.4)
    PdfA1a,
    /// ISO 19005-1:2005 Level B Archival Preservation (PDF 1.4)
    PdfA1b,
    /// ISO 19005-2:2011 Level A Archival Preservation with full tagging (PDF 1.7)
    PdfA2a,
    /// ISO 19005-2:2011 Level B Archival Preservation (PDF 1.7)
    PdfA2b,
    /// ISO 19005-2:2011 Level U Archival Preservation with Unicode mapping (PDF 1.7)
    PdfA2u,
    /// ISO 19005-3:2012 Level A Archival with Embedded Files & tagging (PDF 1.7)
    PdfA3a,
    /// ISO 19005-3:2012 Level B Archival with Embedded Files (PDF 1.7)
    PdfA3b,
    /// ISO 19005-4:2020 Archival Preservation (PDF 2.0)
    PdfA4,
    /// ISO 15930-1:2001 Prepress Graphics Exchange CMYK Only (PDF 1.4)
    PdfX1a,
    /// ISO 15930-3:2002 Prepress Graphics Exchange Color Managed (PDF 1.4)
    PdfX3,
    /// ISO 15930-7:2010 Prepress Graphics Exchange with Transparency (PDF 1.7)
    PdfX4,
    /// ISO 15930-8:2010 Prepress Graphics Exchange Partial/External Content (PDF 1.6)
    PdfX5,
    /// ISO 24517-1:2008 Engineering Document Format (PDF 1.6)
    PdfE1,
}

impl StandardFormat {
    /// All supported international standard profiles in canonical display order.
    pub const ALL: &'static [StandardFormat] = &[
        Self::PdfA1a,
        Self::PdfA1b,
        Self::PdfA2a,
        Self::PdfA2b,
        Self::PdfA2u,
        Self::PdfA3a,
        Self::PdfA3b,
        Self::PdfA4,
        Self::PdfX1a,
        Self::PdfX3,
        Self::PdfX4,
        Self::PdfX5,
        Self::PdfE1,
    ];

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::PdfA1a => "PDF/A-1a (ISO 19005-1)",
            Self::PdfA1b => "PDF/A-1b (ISO 19005-1)",
            Self::PdfA2a => "PDF/A-2a (ISO 19005-2)",
            Self::PdfA2b => "PDF/A-2b (ISO 19005-2)",
            Self::PdfA2u => "PDF/A-2u (ISO 19005-2)",
            Self::PdfA3a => "PDF/A-3a (ISO 19005-3)",
            Self::PdfA3b => "PDF/A-3b (ISO 19005-3)",
            Self::PdfA4 => "PDF/A-4 (ISO 19005-4:2020)",
            Self::PdfX1a => "PDF/X-1a (ISO 15930-1:2001)",
            Self::PdfX3 => "PDF/X-3 (ISO 15930-3:2002)",
            Self::PdfX4 => "PDF/X-4 (ISO 15930-7:2010)",
            Self::PdfX5 => "PDF/X-5 (ISO 15930-8:2010)",
            Self::PdfE1 => "PDF/E-1 (ISO 24517-1:2008)",
        }
    }

    pub fn pdf_version(&self) -> (u8, u8) {
        match self {
            Self::PdfA1a | Self::PdfA1b | Self::PdfX1a | Self::PdfX3 => (1, 4),
            Self::PdfX5 | Self::PdfE1 => (1, 6),
            Self::PdfA2a
            | Self::PdfA2b
            | Self::PdfA2u
            | Self::PdfA3a
            | Self::PdfA3b
            | Self::PdfX4 => (1, 7),
            Self::PdfA4 => (2, 0),
        }
    }

    pub fn is_pdf_a(&self) -> bool {
        matches!(
            self,
            Self::PdfA1a
                | Self::PdfA1b
                | Self::PdfA2a
                | Self::PdfA2b
                | Self::PdfA2u
                | Self::PdfA3a
                | Self::PdfA3b
                | Self::PdfA4
        )
    }

    pub fn is_level_a(&self) -> bool {
        matches!(self, Self::PdfA1a | Self::PdfA2a | Self::PdfA3a)
    }

    pub fn is_pdf_x(&self) -> bool {
        matches!(self, Self::PdfX1a | Self::PdfX3 | Self::PdfX4 | Self::PdfX5)
    }

    pub fn requires_transparency_flattening(&self) -> bool {
        matches!(
            self,
            Self::PdfA1a | Self::PdfA1b | Self::PdfX1a | Self::PdfX3
        )
    }
}

/// Configuration options for converting a PDF to a standard format (FR-22.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StandardConversionConfig {
    pub target: StandardFormat,
    pub icc_profile: StandardIccProfile,
    pub remove_javascript: bool,
    pub remove_encryption: bool,
    pub convert_colors_to_cmyk: bool,
    pub embed_output_intent: bool,
    pub embed_xmp_metadata: bool,
}

impl Default for StandardConversionConfig {
    fn default() -> Self {
        Self {
            target: StandardFormat::PdfA1b,
            icc_profile: StandardIccProfile::SRgb,
            remove_javascript: true,
            remove_encryption: true,
            convert_colors_to_cmyk: false,
            embed_output_intent: true,
            embed_xmp_metadata: true,
        }
    }
}

/// Report summarizing actions taken during standard conversion (FR-22.4, FR-22.5).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StandardConversionReport {
    pub target: Option<StandardFormat>,
    pub is_success: bool,
    pub actions_applied: Vec<String>,
    pub target_version: (u8, u8),
}

/// Single item checked during standard compliance audit (FR-22.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandardCheckResult {
    pub code: String,
    pub description: String,
    pub passed: bool,
    pub details: String,
}

/// Conformance validation report for a standard profile (FR-22.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandardValidationReport {
    pub standard: StandardFormat,
    pub is_compliant: bool,
    pub checks: Vec<StandardCheckResult>,
}

fn escape_xml(input: &str) -> String {
    quick_xml::escape::escape(input).into_owned()
}

fn generate_standard_xmp_inner(
    standard: StandardFormat,
    doc_title: &str,
    producer: &str,
    include_pdf_ua: bool,
) -> Vec<u8> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let safe_title = escape_xml(doc_title);
    let safe_producer = escape_xml(producer);

    let (schema_ns, id_tags) = match standard {
        StandardFormat::PdfA1a => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>1</pdfaid:part>\n      <pdfaid:conformance>A</pdfaid:conformance>",
        ),
        StandardFormat::PdfA1b => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>1</pdfaid:part>\n      <pdfaid:conformance>B</pdfaid:conformance>",
        ),
        StandardFormat::PdfA2a => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>2</pdfaid:part>\n      <pdfaid:conformance>A</pdfaid:conformance>",
        ),
        StandardFormat::PdfA2b => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>2</pdfaid:part>\n      <pdfaid:conformance>B</pdfaid:conformance>",
        ),
        StandardFormat::PdfA2u => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>2</pdfaid:part>\n      <pdfaid:conformance>U</pdfaid:conformance>",
        ),
        StandardFormat::PdfA3a => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>3</pdfaid:part>\n      <pdfaid:conformance>A</pdfaid:conformance>",
        ),
        StandardFormat::PdfA3b => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>3</pdfaid:part>\n      <pdfaid:conformance>B</pdfaid:conformance>",
        ),
        StandardFormat::PdfA4 => (
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"",
            "<pdfaid:part>4</pdfaid:part>\n      <pdfaid:rev>2020</pdfaid:rev>",
        ),
        StandardFormat::PdfX1a => (
            "xmlns:pdfx=\"http://ns.adobe.com/pdfx/1.3/\" xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\"",
            "<pdfx:GTS_PDFXVersion>PDF/X-1:2001</pdfx:GTS_PDFXVersion>\n      <pdfx:GTS_PDFXConformance>PDF/X-1a:2001</pdfx:GTS_PDFXConformance>",
        ),
        StandardFormat::PdfX3 => (
            "xmlns:pdfx=\"http://ns.adobe.com/pdfx/1.3/\"",
            "<pdfx:GTS_PDFXVersion>PDF/X-3:2002</pdfx:GTS_PDFXVersion>",
        ),
        StandardFormat::PdfX4 => (
            "xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\"",
            "<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>",
        ),
        StandardFormat::PdfX5 => (
            "xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\"",
            "<pdfxid:GTS_PDFXVersion>PDF/X-5</pdfxid:GTS_PDFXVersion>",
        ),
        StandardFormat::PdfE1 => (
            "xmlns:pdfe=\"http://www.aiim.org/pdfe/ns/id/\"",
            "<pdfe:GTS_PDFEVersion>PDF/E-1</pdfe:GTS_PDFEVersion>",
        ),
    };

    let (ua_ns, ua_tag) = if include_pdf_ua {
        (
            "\n        xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"",
            "\n      <pdfuaid:part>1</pdfuaid:part>",
        )
    } else {
        ("", "")
    };

    let xml = format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n  \
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n    \
<rdf:Description rdf:about=\"\"\n        \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n        \
xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n        \
xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"\n        \
{schema_ns}{ua_ns}>\n      \
<dc:format>application/pdf</dc:format>\n      \
<dc:title>\n        <rdf:Alt>\n          <rdf:li xml:lang=\"x-default\">{safe_title}</rdf:li>\n        </rdf:Alt>\n      </dc:title>\n      \
<xmp:CreateDate>{now}</xmp:CreateDate>\n      \
<xmp:ModifyDate>{now}</xmp:ModifyDate>\n      \
<pdf:Producer>{safe_producer}</pdf:Producer>\n      \
{id_tags}{ua_tag}\n    \
</rdf:Description>\n  \
</rdf:RDF>\n\
</x:xmpmeta>\n\
<?xpacket end=\"w\"?>\n"
    );

    xml.into_bytes()
}

/// Generates ISO-conformant XMP metadata XML byte packet (FR-22.6).
pub fn generate_standard_xmp(standard: StandardFormat, doc_title: &str, producer: &str) -> Vec<u8> {
    generate_standard_xmp_inner(standard, doc_title, producer, false)
}

/// Generates combined ISO-conformant XMP metadata for simultaneous PDF/A and PDF/UA-1 compliance (FR-22.6, FR-22.7).
pub fn generate_standard_xmp_with_pdf_ua(
    standard: StandardFormat,
    doc_title: &str,
    producer: &str,
) -> Vec<u8> {
    generate_standard_xmp_inner(standard, doc_title, producer, true)
}

fn embed_xmp_packet(doc: &mut PdfDocument, xmp_bytes: Vec<u8>) -> Result<()> {
    let cat_id = doc.root_id;
    let meta_id = doc.next_object_id();
    let mut dict = PdfDictionary::new();
    dict.insert("Type", PdfName::new("Metadata"));
    dict.insert("Subtype", PdfName::new("XML"));
    let stream = PdfStream::with_plain_data(dict, xmp_bytes);
    doc.objects.insert(meta_id, Object::Stream(stream));

    if let Some(cat) = doc.objects.get_mut(&cat_id).and_then(Object::as_dict_mut) {
        cat.insert("Metadata", Object::Reference(meta_id));
    }

    Ok(())
}

/// Embeds an ISO-conformant XMP metadata stream into the document catalog (FR-22.6).
pub fn embed_standard_xmp_metadata(doc: &mut PdfDocument, standard: StandardFormat) -> Result<()> {
    let doc_title = get_document_info(doc)
        .ok()
        .and_then(|info| info.title)
        .unwrap_or_else(|| "Conformant Document".to_string());
    let producer = "RavPDF Standards Compliance Engine (ISO 32000)";
    let xmp_bytes = generate_standard_xmp(standard, &doc_title, producer);
    embed_xmp_packet(doc, xmp_bytes)
}

fn is_javascript_action(doc: &PdfDocument, obj: &Object) -> bool {
    doc.resolve(obj)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_name("S"))
        == Some("JavaScript")
}

fn strip_javascript_from_aa(doc: &mut PdfDocument, owner_id: ObjectId) -> usize {
    let aa_ref = doc
        .get_object(owner_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get("AA"))
        .and_then(Object::as_reference);

    let mut removed = 0;
    if let Some(aa_id) = aa_ref {
        let keys: Vec<PdfName> = doc
            .get_object(aa_id)
            .and_then(Object::as_dict)
            .map(|aa| {
                aa.map
                    .iter()
                    .filter(|(_, v)| is_javascript_action(doc, v))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !keys.is_empty() {
            let empty = if let Some(aa) = doc.get_object_mut(aa_id).and_then(Object::as_dict_mut) {
                for k in &keys {
                    aa.map.remove(k);
                    removed += 1;
                }
                aa.map.is_empty()
            } else {
                false
            };
            if empty {
                if let Some(owner) = doc.get_object_mut(owner_id).and_then(Object::as_dict_mut) {
                    owner.remove("AA");
                }
            }
        }
    } else {
        let keys: Vec<PdfName> = doc
            .get_object(owner_id)
            .and_then(Object::as_dict)
            .and_then(|d| d.get_dict("AA"))
            .map(|aa| {
                aa.map
                    .iter()
                    .filter(|(_, v)| is_javascript_action(doc, v))
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !keys.is_empty() {
            if let Some(owner) = doc.get_object_mut(owner_id).and_then(Object::as_dict_mut) {
                let empty = if let Some(aa) = owner.get_dict_mut("AA") {
                    for k in &keys {
                        aa.map.remove(k);
                        removed += 1;
                    }
                    aa.map.is_empty()
                } else {
                    false
                };
                if empty {
                    owner.remove("AA");
                }
            }
        }
    }
    removed
}

/// Removes JavaScript entries from `/Names /JavaScript`, `/OpenAction`, catalog `/AA`, page `/AA`, and annotations.
fn strip_all_javascript(doc: &mut PdfDocument) -> usize {
    let mut removed = 0;
    let cat_id = doc.root_id;

    // 1. /Names /JavaScript (inline or indirect /Names)
    let names_ref = doc
        .catalog()
        .and_then(|c| c.get("Names"))
        .and_then(Object::as_reference);
    if let Some(names_id) = names_ref {
        if let Some(names) = doc.get_object_mut(names_id).and_then(Object::as_dict_mut) {
            if names.remove("JavaScript").is_some() {
                removed += 1;
            }
        }
    } else if let Some(cat) = doc.get_object_mut(cat_id).and_then(Object::as_dict_mut) {
        if let Some(names) = cat.get_dict_mut("Names") {
            if names.remove("JavaScript").is_some() {
                removed += 1;
            }
        }
    }

    // 2. Catalog /OpenAction
    let open_action_is_js = doc
        .catalog()
        .and_then(|c| c.get("OpenAction"))
        .map(|oa| is_javascript_action(doc, oa))
        .unwrap_or(false);
    if open_action_is_js {
        if let Some(cat) = doc.get_object_mut(cat_id).and_then(Object::as_dict_mut) {
            if cat.remove("OpenAction").is_some() {
                removed += 1;
            }
        }
    }

    // 3. Catalog /AA
    removed += strip_javascript_from_aa(doc, cat_id);

    // 4. Page /AA and annotation /A + /AA
    for pid in doc.page_ids() {
        removed += strip_javascript_from_aa(doc, pid);
        let annot_ids: Vec<ObjectId> = doc
            .get_object(pid)
            .and_then(Object::as_dict)
            .and_then(|p| p.get("Annots"))
            .and_then(|a| doc.resolve(a))
            .and_then(Object::as_array)
            .map(|arr| arr.iter().filter_map(Object::as_reference).collect())
            .unwrap_or_default();
        for aid in annot_ids {
            let a_is_js = doc
                .get_object(aid)
                .and_then(Object::as_dict)
                .and_then(|d| d.get("A"))
                .map(|a| is_javascript_action(doc, a))
                .unwrap_or(false);
            if a_is_js {
                if let Some(ad) = doc.get_object_mut(aid).and_then(Object::as_dict_mut) {
                    ad.remove("A");
                    removed += 1;
                }
            }
            removed += strip_javascript_from_aa(doc, aid);
        }
    }

    removed
}

fn find_javascript_violations(doc: &PdfDocument) -> Vec<String> {
    let mut hits = Vec::new();
    let Some(cat) = doc.catalog() else {
        return hits;
    };

    if cat
        .get("Names")
        .and_then(|n| doc.resolve(n))
        .and_then(Object::as_dict)
        .and_then(|n| n.get("JavaScript"))
        .is_some()
    {
        hits.push("/Names /JavaScript".to_string());
    }

    if let Some(oa) = cat.get("OpenAction") {
        if is_javascript_action(doc, oa) {
            hits.push("Catalog /OpenAction".to_string());
        }
    }

    if let Some(aa) = cat
        .get("AA")
        .and_then(|a| doc.resolve(a))
        .and_then(Object::as_dict)
    {
        for (k, v) in &aa.map {
            if is_javascript_action(doc, v) {
                hits.push(format!("Catalog /AA /{}", k.as_str()));
            }
        }
    }

    for (idx, pid) in doc.page_ids().into_iter().enumerate() {
        let Some(pd) = doc.get_object(pid).and_then(Object::as_dict) else {
            continue;
        };
        if let Some(aa) = pd
            .get("AA")
            .and_then(|a| doc.resolve(a))
            .and_then(Object::as_dict)
        {
            for (k, v) in &aa.map {
                if is_javascript_action(doc, v) {
                    hits.push(format!("Page {} /AA /{}", idx + 1, k.as_str()));
                }
            }
        }
        if let Some(annots) = pd
            .get("Annots")
            .and_then(|a| doc.resolve(a))
            .and_then(Object::as_array)
        {
            for a_obj in annots {
                let Some(ad) = doc.resolve(a_obj).and_then(Object::as_dict) else {
                    continue;
                };
                if let Some(act) = ad.get("A") {
                    if is_javascript_action(doc, act) {
                        hits.push(format!("Page {} annotation /A", idx + 1));
                    }
                }
                if let Some(aa) = ad
                    .get("AA")
                    .and_then(|x| doc.resolve(x))
                    .and_then(Object::as_dict)
                {
                    for (k, v) in &aa.map {
                        if is_javascript_action(doc, v) {
                            hits.push(format!("Page {} annotation /AA /{}", idx + 1, k.as_str()));
                        }
                    }
                }
            }
        }
    }

    hits
}

fn find_transparency_violations(doc: &PdfDocument) -> Vec<String> {
    let mut hits = Vec::new();
    for (idx, pid) in doc.page_ids().into_iter().enumerate() {
        if let Some(pd) = doc.get_object(pid).and_then(Object::as_dict) {
            if let Some(grp) = pd
                .get("Group")
                .and_then(|g| doc.resolve(g))
                .and_then(Object::as_dict)
            {
                if grp.get_name("S") == Some("Transparency") {
                    hits.push(format!("Page {} /Group /S /Transparency", idx + 1));
                }
            }
        }
    }

    for (&id, obj) in &doc.objects {
        let Some(dict) = obj.as_dict() else {
            continue;
        };
        let is_gs = dict.get_name("Type") == Some("ExtGState")
            || dict.contains_key("ca")
            || dict.contains_key("CA")
            || dict.contains_key("BM");
        if !is_gs {
            continue;
        }
        if let Some(v) = dict.get_f64("ca") {
            if v < 0.999 {
                hits.push(format!(
                    "ExtGState {} {} R /ca={}",
                    id.number, id.generation, v
                ));
            }
        }
        if let Some(v) = dict.get_f64("CA") {
            if v < 0.999 {
                hits.push(format!(
                    "ExtGState {} {} R /CA={}",
                    id.number, id.generation, v
                ));
            }
        }
        if let Some(bm) = dict.get_name("BM") {
            if bm != "Normal" && bm != "Compatible" {
                hits.push(format!(
                    "ExtGState {} {} R /BM=/{}",
                    id.number, id.generation, bm
                ));
            }
        }
    }

    hits
}

fn validate_xmp_bytes(
    bytes: &[u8],
    standard: StandardFormat,
    require_pdf_ua: bool,
) -> (bool, String) {
    let Ok(xml) = std::str::from_utf8(bytes) else {
        return (false, "XMP /Metadata stream is not valid UTF-8".into());
    };

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut active_tag: Option<String> = None;
    let mut values: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                active_tag = Some(name);
            }
            Ok(Event::Text(ref e)) => {
                if let Some(ref tag) = active_tag {
                    if let Ok(text) = e.unescape() {
                        values.entry(tag.clone()).or_default().push_str(&text);
                    }
                }
            }
            Ok(Event::End(_)) => {
                active_tag = None;
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return (false, format!("XMP XML parse error: {}", err));
            }
            _ => {}
        }
        buf.clear();
    }

    let expected_ok = match standard {
        StandardFormat::PdfA1a => {
            values.get("pdfaid:part").map(String::as_str) == Some("1")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("A")
        }
        StandardFormat::PdfA1b => {
            values.get("pdfaid:part").map(String::as_str) == Some("1")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("B")
        }
        StandardFormat::PdfA2a => {
            values.get("pdfaid:part").map(String::as_str) == Some("2")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("A")
        }
        StandardFormat::PdfA2b => {
            values.get("pdfaid:part").map(String::as_str) == Some("2")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("B")
        }
        StandardFormat::PdfA2u => {
            values.get("pdfaid:part").map(String::as_str) == Some("2")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("U")
        }
        StandardFormat::PdfA3a => {
            values.get("pdfaid:part").map(String::as_str) == Some("3")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("A")
        }
        StandardFormat::PdfA3b => {
            values.get("pdfaid:part").map(String::as_str) == Some("3")
                && values.get("pdfaid:conformance").map(String::as_str) == Some("B")
        }
        StandardFormat::PdfA4 => {
            values.get("pdfaid:part").map(String::as_str) == Some("4")
                && values.get("pdfaid:rev").map(String::as_str) == Some("2020")
        }
        StandardFormat::PdfX1a => {
            values.get("pdfx:GTS_PDFXVersion").map(String::as_str) == Some("PDF/X-1:2001")
                && values.get("pdfx:GTS_PDFXConformance").map(String::as_str)
                    == Some("PDF/X-1a:2001")
        }
        StandardFormat::PdfX3 => {
            values.get("pdfx:GTS_PDFXVersion").map(String::as_str) == Some("PDF/X-3:2002")
        }
        StandardFormat::PdfX4 => {
            values.get("pdfxid:GTS_PDFXVersion").map(String::as_str) == Some("PDF/X-4")
        }
        StandardFormat::PdfX5 => {
            values.get("pdfxid:GTS_PDFXVersion").map(String::as_str) == Some("PDF/X-5")
        }
        StandardFormat::PdfE1 => {
            values.get("pdfe:GTS_PDFEVersion").map(String::as_str) == Some("PDF/E-1")
        }
    };

    if !expected_ok {
        return (
            false,
            format!(
                "XMP XML is well-formed but lacks required identification tags for {}",
                standard.display_name()
            ),
        );
    }

    if require_pdf_ua && values.get("pdfuaid:part").map(String::as_str) != Some("1") {
        return (
            false,
            "XMP XML lacks required <pdfuaid:part>1</pdfuaid:part> identification tag".into(),
        );
    }

    (
        true,
        format!(
            "Parsed valid XMP XML with required schema tags for {}{}",
            standard.display_name(),
            if require_pdf_ua { " + PDF/UA-1" } else { "" }
        ),
    )
}

/// Converts a PDF document to adhere to the designated ISO standard format (FR-22.1 - FR-22.6).
pub fn convert_to_standard(
    doc: &mut PdfDocument,
    config: &StandardConversionConfig,
) -> Result<StandardConversionReport> {
    let mut actions = Vec::new();

    // 1. Set PDF Specification Version
    let ver = config.target.pdf_version();
    doc.version = ver;
    actions.push(format!(
        "Set PDF Specification version to %PDF-{}.{}",
        ver.0, ver.1
    ));

    // 2. Reject encrypted documents instead of stripping /Encrypt without decrypting (FR-22.5)
    if (config.remove_encryption || config.target.is_pdf_a() || config.target.is_pdf_x())
        && doc.trailer.contains_key("Encrypt")
    {
        return Err(ravpdf_core::error::PdfError::DecryptionError(
            "Cannot convert encrypted PDF to an ISO standard without decrypting it first (FR-22.5)"
                .into(),
        )
        .into());
    }

    // 3. Remove JavaScript across catalog, /Names, /OpenAction, /AA, and annotations for all PDF/A
    if config.remove_javascript || config.target.is_pdf_a() {
        let js_removed = strip_all_javascript(doc);
        if js_removed > 0 {
            actions.push(format!("Removed {} JavaScript entry/action(s)", js_removed));
        }
    }

    // 4. Flatten transparency for PDF/A-1a, PDF/A-1b, PDF/X-1a, and PDF/X-3 (FR-22.5)
    if config.target.requires_transparency_flattening() {
        let flat = flatten_document_transparency(doc, &TransparencyFlattenConfig::default())?;
        if flat.extgstate_flattened > 0 || flat.groups_removed > 0 {
            actions.push(format!(
                "Flattened transparency ({} ExtGState, {} page group(s))",
                flat.extgstate_flattened, flat.groups_removed
            ));
        }
    }

    // 5. Convert colors to CMYK if required by PDF/X-1a or requested
    if config.convert_colors_to_cmyk || config.target == StandardFormat::PdfX1a {
        let converted = convert_document_colors(doc, "DeviceCMYK")?;
        actions.push(format!(
            "Converted {} content streams to DeviceCMYK ({})",
            converted,
            StandardIccProfile::USWebCoatedSWOP.display_name()
        ));
    }

    // 6. Ensure TrimBox/ArtBox exists on every page for PDF/X (FR-22.2)
    if config.target.is_pdf_x() {
        let page_ids = doc.page_ids();
        let mut trim_added = 0;
        for pid in page_ids {
            let media_box = doc
                .get_object(pid)
                .and_then(Object::as_dict)
                .and_then(|pd| doc.resolve_box(pd, "MediaBox"))
                .unwrap_or([0.0, 0.0, 612.0, 792.0]);
            if let Some(p_dict) = doc.get_object_mut(pid).and_then(Object::as_dict_mut) {
                if !p_dict.contains_key("TrimBox") && !p_dict.contains_key("ArtBox") {
                    p_dict.insert(
                        "TrimBox",
                        Object::Array(media_box.iter().copied().map(Object::Real).collect()),
                    );
                    trim_added += 1;
                }
            }
        }
        if trim_added > 0 {
            actions.push(format!(
                "Set default /TrimBox from /MediaBox on {} page(s)",
                trim_added
            ));
        }
    }

    // 7. Embed Output Intent conforming to profile
    if config.embed_output_intent {
        let (cond, reg) = if config.target.is_pdf_x() {
            ("CGATS TR 001", "http://www.color.org")
        } else {
            ("sRGB IEC61966-2.1", "http://www.color.org")
        };
        embed_output_intent(doc, config.icc_profile, cond, reg)?;
        actions.push(format!(
            "Embedded ISO OutputIntent with ICC profile ({})",
            config.icc_profile.display_name()
        ));
    }

    // 8. Ensure Level A PDF/A tagging & accessibility metadata (FR-22.1, FR-22.5)
    if config.target.is_level_a() {
        let default_title = get_document_info(doc)
            .ok()
            .and_then(|info| info.title)
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "Accessible Archival Document".to_string());
        let _ = remediate_all_automatic(doc, &default_title, "en-US")?;
        actions
            .push("Applied Level A tagging (/MarkInfo, /StructTreeRoot, /Lang, /Tabs /S)".into());
    }

    // 9. Embed XMP Metadata
    if config.embed_xmp_metadata {
        embed_standard_xmp_metadata(doc, config.target)?;
        actions.push(format!(
            "Embedded ISO XMP metadata package for {}",
            config.target.display_name()
        ));
    }

    // 10. Ensure Standard Fonts in Page Resources
    let page_ids = doc.page_ids();
    let mut font_injected = 0;
    for &pid in &page_ids {
        if let Some(p_dict) = doc.objects.get_mut(&pid).and_then(Object::as_dict_mut) {
            let res = p_dict
                .map
                .entry(PdfName::new("Resources"))
                .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
            if let Object::Dictionary(res_dict) = res {
                let font = res_dict
                    .map
                    .entry(PdfName::new("Font"))
                    .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));
                if let Object::Dictionary(f_dict) = font {
                    if !f_dict.contains_key("F1") {
                        let mut std_font = PdfDictionary::new();
                        std_font.insert("Type", PdfName::new("Font"));
                        std_font.insert("Subtype", PdfName::new("Type1"));
                        std_font.insert("BaseFont", PdfName::new("Helvetica"));
                        std_font.insert("Encoding", PdfName::new("WinAnsiEncoding"));
                        f_dict.insert("F1", Object::Dictionary(std_font));
                        font_injected += 1;
                    }
                }
            }
        }
    }
    if font_injected > 0 {
        actions.push(format!(
            "Resolved Font dictionaries on {} page(s)",
            font_injected
        ));
    }

    Ok(StandardConversionReport {
        target: Some(config.target),
        is_success: true,
        actions_applied: actions,
        target_version: ver,
    })
}

/// Converts a PDF document to satisfy both a target PDF/A standard and PDF/UA-1 simultaneously (FR-22.7).
pub fn convert_to_pdfa_and_pdfua(
    doc: &mut PdfDocument,
    config: &StandardConversionConfig,
    default_title: &str,
    default_lang: &str,
) -> Result<StandardConversionReport> {
    if !config.target.is_pdf_a() {
        return Err(anyhow!(
            "Combined PDF/A+PDF/UA conversion requires a PDF/A target format, got {}",
            config.target.display_name()
        ));
    }

    let mut report = convert_to_standard(doc, config)?;
    let _ = remediate_all_automatic(doc, default_title, default_lang)?;
    report.actions_applied.push(
        "Applied PDF/UA-1 accessibility remediation (/MarkInfo, /StructTreeRoot, /Lang, /Title, /DisplayDocTitle, /Tabs /S)".into(),
    );

    let title = get_document_info(doc)
        .ok()
        .and_then(|info| info.title)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| default_title.to_string());
    let xmp_bytes = generate_standard_xmp_with_pdf_ua(
        config.target,
        &title,
        "RavPDF Standards Compliance Engine (ISO 32000)",
    );
    embed_xmp_packet(doc, xmp_bytes)?;
    report.actions_applied.push(format!(
        "Embedded combined {} + PDF/UA-1 XMP metadata packet",
        config.target.display_name()
    ));

    Ok(report)
}

fn validate_standard_inner(
    doc: &PdfDocument,
    standard: StandardFormat,
    require_pdf_ua: bool,
) -> StandardValidationReport {
    let mut checks = Vec::new();
    let mut is_compliant = true;

    // Check 1: Version requirement
    let target_ver = standard.pdf_version();
    let version_match = doc.version == target_ver;
    if !version_match {
        is_compliant = false;
    }
    checks.push(StandardCheckResult {
        code: "STD-VER-01".into(),
        description: "PDF Version Header Matching".into(),
        passed: version_match,
        details: format!(
            "Document version %PDF-{}.{}, expected %PDF-{}.{}",
            doc.version.0, doc.version.1, target_ver.0, target_ver.1
        ),
    });

    // Check 2: Encryption presence
    let has_encryption = doc.trailer.contains_key("Encrypt");
    let encryption_ok = !(standard.is_pdf_a() || standard.is_pdf_x()) || !has_encryption;
    if !encryption_ok {
        is_compliant = false;
    }
    checks.push(StandardCheckResult {
        code: "STD-ENC-01".into(),
        description: "Standard Encryption Restriction".into(),
        passed: encryption_ok,
        details: if encryption_ok {
            "Encryption compliance verified".into()
        } else {
            "PDF/A and PDF/X strictly prohibit encryption".into()
        },
    });

    // Check 3: OutputIntent presence
    let output_intents = crate::color_management::get_output_intents(doc).unwrap_or_default();
    let oi_ok = !output_intents.is_empty();
    if !oi_ok {
        is_compliant = false;
    }
    checks.push(StandardCheckResult {
        code: "STD-OI-01".into(),
        description: "OutputIntent Dictionary Presence".into(),
        passed: oi_ok,
        details: if oi_ok {
            format!("Found {} OutputIntent(s)", output_intents.len())
        } else {
            "Mandatory OutputIntent missing".into()
        },
    });

    // Check 4: Metadata stream presence + real XML schema verification
    let xmp_check = match doc
        .catalog()
        .and_then(|c| c.get("Metadata"))
        .and_then(|m| doc.resolve(m))
    {
        Some(Object::Stream(s)) => match s.decode() {
            Ok(bytes) => validate_xmp_bytes(&bytes, standard, require_pdf_ua),
            Err(e) => (false, format!("Failed to decode /Metadata stream: {}", e)),
        },
        Some(_) => (false, "/Metadata entry is not a stream object".into()),
        None => (
            false,
            "Required /Metadata stream missing from document catalog".into(),
        ),
    };
    if !xmp_check.0 {
        is_compliant = false;
    }
    checks.push(StandardCheckResult {
        code: "STD-XMP-01".into(),
        description: "XMP Metadata Stream & Schema Validation".into(),
        passed: xmp_check.0,
        details: xmp_check.1,
    });

    // Check 5: JavaScript prohibition for ALL PDF/A profiles
    if standard.is_pdf_a() {
        let js_hits = find_javascript_violations(doc);
        let js_ok = js_hits.is_empty();
        if !js_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-JS-01".into(),
            description: "PDF/A JavaScript Prohibition".into(),
            passed: js_ok,
            details: if js_ok {
                "No executable JavaScript actions found".into()
            } else {
                format!("Disallowed JavaScript found at: {}", js_hits.join(", "))
            },
        });
    }

    // Check 6: Transparency prohibition for PDF/A-1a/1b, PDF/X-1a, PDF/X-3
    if standard.requires_transparency_flattening() {
        let trn_hits = find_transparency_violations(doc);
        let trn_ok = trn_hits.is_empty();
        if !trn_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-TRN-01".into(),
            description: "Transparency Prohibition".into(),
            passed: trn_ok,
            details: if trn_ok {
                "No disallowed transparency groups, opacity, or blend modes found".into()
            } else {
                format!("Disallowed transparency found: {}", trn_hits.join(", "))
            },
        });
    }

    // Check 7: Font embedding, embedding permissions (OS/2 fsType), and Unicode mapping (FR-22.5, FR-25.4)
    if standard.is_pdf_a() || standard.is_pdf_x() {
        const STANDARD_14: &[&str] = &[
            "Courier",
            "Courier-Bold",
            "Courier-Oblique",
            "Courier-BoldOblique",
            "Helvetica",
            "Helvetica-Bold",
            "Helvetica-Oblique",
            "Helvetica-BoldOblique",
            "Times-Roman",
            "Times-Bold",
            "Times-Italic",
            "Times-BoldItalic",
            "Symbol",
            "ZapfDingbats",
        ];
        let font_issues: Vec<String> = crate::fonts::audit_document_fonts(doc)
            .into_iter()
            .filter_map(|f| {
                let raw_name = f
                    .base_font
                    .split_once('+')
                    .filter(|(p, _)| p.len() == 6 && p.bytes().all(|b| b.is_ascii_uppercase()))
                    .map_or(f.base_font.as_str(), |(_, rest)| rest);
                let is_std14 = STANDARD_14.contains(&raw_name);

                if !is_std14 && !f.is_embedded {
                    return Some(format!("{} (not embedded)", f.base_font));
                }
                if let Some(insp) = &f.inspection {
                    if !insp.embedding_allowed {
                        return Some(format!("{} (OS/2 fsType restricts embedding)", f.base_font));
                    }
                }
                if (matches!(standard, StandardFormat::PdfA2u) || standard.is_level_a())
                    && !is_std14
                    && !f.has_to_unicode
                {
                    return Some(format!("{} (missing /ToUnicode map)", f.base_font));
                }
                None
            })
            .collect();
        let fonts_ok = font_issues.is_empty();
        if !fonts_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-FONT-01".into(),
            description: "Font Embedding, Permissions & Unicode Mapping".into(),
            passed: fonts_ok,
            details: if fonts_ok {
                "All audited fonts meet embedding and Unicode mapping requirements".into()
            } else {
                format!("Font compliance issues: {}", font_issues.join("; "))
            },
        });
    }

    // Check 8: TrimBox/ArtBox required for all PDF/X profiles
    if standard.is_pdf_x() {
        let mut missing_pages = Vec::new();
        for (idx, pid) in doc.page_ids().into_iter().enumerate() {
            let has_box = doc
                .get_object(pid)
                .and_then(Object::as_dict)
                .map(|pd| pd.contains_key("TrimBox") || pd.contains_key("ArtBox"))
                .unwrap_or(false);
            if !has_box {
                missing_pages.push(idx + 1);
            }
        }
        let box_ok = missing_pages.is_empty();
        if !box_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-BOX-01".into(),
            description: "PDF/X TrimBox/ArtBox Presence".into(),
            passed: box_ok,
            details: if box_ok {
                "All pages define /TrimBox or /ArtBox".into()
            } else {
                format!("Pages missing /TrimBox and /ArtBox: {:?}", missing_pages)
            },
        });
    }

    // Check 8: Level A tagging & language requirements (1a/2a/3a)
    if standard.is_level_a() {
        let cat = doc.catalog();
        let marked = cat
            .and_then(|c| c.get("MarkInfo"))
            .and_then(|m| doc.resolve(m))
            .and_then(Object::as_dict)
            .and_then(|m| m.get_bool("Marked"))
            .unwrap_or(false);
        let has_tree = cat.and_then(|c| c.get("StructTreeRoot")).is_some();
        let has_lang = cat
            .and_then(|c| c.get_str("Lang"))
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let tag_ok = marked && has_tree && has_lang;
        if !tag_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-TAG-01".into(),
            description: "PDF/A Level A Logical Tagging & Language".into(),
            passed: tag_ok,
            details: format!(
                "Marked={}, StructTreeRoot={}, Lang={}",
                marked, has_tree, has_lang
            ),
        });
    }

    // Check 9: Full PDF/UA-1 accessibility rules when dual compliance requested (FR-22.7)
    if require_pdf_ua {
        let ua_ok = match audit_accessibility(doc) {
            Ok(report) => report.failed_count == 0,
            Err(_) => false,
        };
        if !ua_ok {
            is_compliant = false;
        }
        checks.push(StandardCheckResult {
            code: "STD-UA-01".into(),
            description: "PDF/UA-1 Accessibility Audit Compliance".into(),
            passed: ua_ok,
            details: if ua_ok {
                "All automated PDF/UA-1 checks passed".into()
            } else {
                "One or more automated PDF/UA-1 accessibility checks failed".into()
            },
        });
    }

    StandardValidationReport {
        standard,
        is_compliant,
        checks,
    }
}

/// Validates a PDF document against standard conformance rules (FR-22.4).
pub fn validate_standard_compliance(
    doc: &PdfDocument,
    standard: StandardFormat,
) -> StandardValidationReport {
    validate_standard_inner(doc, standard, false)
}

/// Validates simultaneous compliance with a PDF/A standard and PDF/UA-1 (FR-22.7).
pub fn validate_pdfa_and_pdfua(
    doc: &PdfDocument,
    standard: StandardFormat,
) -> StandardValidationReport {
    validate_standard_inner(doc, standard, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_core::object::PdfString;

    #[test]
    fn test_xmp_generation_and_schemas() {
        let xmp_pdfa = generate_standard_xmp(StandardFormat::PdfA1b, "Test & <Doc>", "RavPDF");
        let s_a = String::from_utf8(xmp_pdfa).expect("valid utf8");
        assert!(s_a.contains("<pdfaid:part>1</pdfaid:part>"));
        assert!(s_a.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
        assert!(s_a.contains("Test &amp; &lt;Doc&gt;"));
        assert!(!s_a.contains("2026-10-24T12:00:00Z"));
        assert!(validate_xmp_bytes(s_a.as_bytes(), StandardFormat::PdfA1b, false).0);

        let xmp_a4 = generate_standard_xmp(StandardFormat::PdfA4, "Archive 2020", "RavPDF");
        assert!(validate_xmp_bytes(&xmp_a4, StandardFormat::PdfA4, false).0);

        let xmp_a2u = generate_standard_xmp(StandardFormat::PdfA2u, "Unicode Archive", "RavPDF");
        assert!(validate_xmp_bytes(&xmp_a2u, StandardFormat::PdfA2u, false).0);

        let xmp_pdfx = generate_standard_xmp(StandardFormat::PdfX1a, "Prepress Job", "RavPDF");
        let s_x = String::from_utf8(xmp_pdfx).expect("valid utf8");
        assert!(s_x.contains("PDF/X-1a:2001"));

        let xmp_x5 = generate_standard_xmp(StandardFormat::PdfX5, "External Prepress", "RavPDF");
        assert!(validate_xmp_bytes(&xmp_x5, StandardFormat::PdfX5, false).0);

        let xmp_pdfe = generate_standard_xmp(StandardFormat::PdfE1, "CAD Drawing", "RavPDF");
        let s_e = String::from_utf8(xmp_pdfe).expect("valid utf8");
        assert!(s_e.contains("<pdfe:GTS_PDFEVersion>PDF/E-1</pdfe:GTS_PDFEVersion>"));
    }

    #[test]
    fn test_convert_to_standard_lifecycle() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfA1b,
            icc_profile: StandardIccProfile::SRgb,
            remove_javascript: true,
            remove_encryption: true,
            convert_colors_to_cmyk: false,
            embed_output_intent: true,
            embed_xmp_metadata: true,
        };

        let report = convert_to_standard(&mut doc, &cfg).expect("conversion");
        assert!(report.is_success);
        assert_eq!(doc.version, (1, 4));

        // Validate compliance (Version, Encryption, OutputIntent, XMP, JS, Transparency, Fonts)
        let val = validate_standard_compliance(&doc, StandardFormat::PdfA1b);
        assert!(val.is_compliant);
        assert_eq!(val.checks.len(), 7);
        assert!(val.checks.iter().all(|c| c.passed));
    }

    #[test]
    fn test_pdfa_validation_rejects_unembedded_custom_font() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfA2u,
            ..Default::default()
        };
        convert_to_standard(&mut doc, &cfg).expect("convert pdf/a-2u");

        let pid = doc.page_ids()[0];
        let mut custom_font = PdfDictionary::new();
        custom_font.insert("Type", PdfName::new("Font"));
        custom_font.insert("Subtype", PdfName::new("TrueType"));
        custom_font.insert("BaseFont", PdfName::new("CorpCustomSans"));
        let mut fonts = PdfDictionary::new();
        fonts.insert("F2", Object::Dictionary(custom_font));
        let mut res = PdfDictionary::new();
        res.insert("Font", Object::Dictionary(fonts));
        doc.get_object_mut(pid)
            .and_then(Object::as_dict_mut)
            .unwrap()
            .insert("Resources", Object::Dictionary(res));

        let val = validate_standard_compliance(&doc, StandardFormat::PdfA2u);
        assert!(!val.is_compliant);
        let font_check = val.checks.iter().find(|c| c.code == "STD-FONT-01").unwrap();
        assert!(!font_check.passed);
        assert!(font_check.details.contains("CorpCustomSans"));
    }

    #[test]
    fn test_all_13_standards_convert_and_validate() {
        for &fmt in StandardFormat::ALL {
            let mut doc = PdfDocument::new();
            doc.add_blank_page(612.0, 792.0);
            let cfg = StandardConversionConfig {
                target: fmt,
                icc_profile: if fmt.is_pdf_x() {
                    StandardIccProfile::USWebCoatedSWOP
                } else {
                    StandardIccProfile::SRgb
                },
                convert_colors_to_cmyk: fmt == StandardFormat::PdfX1a,
                ..Default::default()
            };
            let rep = convert_to_standard(&mut doc, &cfg).expect("convert");
            assert!(rep.is_success);
            assert_eq!(doc.version, fmt.pdf_version());

            let val = validate_standard_compliance(&doc, fmt);
            assert!(
                val.is_compliant,
                "Format {:?} failed checks: {:?}",
                fmt,
                val.checks.iter().filter(|c| !c.passed).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_pdfa1a_flattens_transparency_strips_openaction_js_and_tags() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let page_id = doc.page_ids()[0];
        let root_id = doc.root_id;

        // Add JS OpenAction and transparency group/ExtGState
        let mut js = PdfDictionary::new();
        js.insert("S", PdfName::new("JavaScript"));
        js.insert("JS", PdfString::from_str("app.alert('hi');"));
        if let Some(cat) = doc.get_object_mut(root_id).and_then(Object::as_dict_mut) {
            cat.insert("OpenAction", Object::Dictionary(js));
        }

        let mut grp = PdfDictionary::new();
        grp.insert("S", PdfName::new("Transparency"));
        if let Some(pd) = doc.get_object_mut(page_id).and_then(Object::as_dict_mut) {
            pd.insert("Group", Object::Dictionary(grp));
        }

        let gs_id = doc.next_object_id();
        let mut gs = PdfDictionary::new();
        gs.insert("Type", PdfName::new("ExtGState"));
        gs.insert("ca", Object::Real(0.5));
        gs.insert("BM", PdfName::new("Multiply"));
        doc.objects.insert(gs_id, Object::Dictionary(gs));

        // Fails before conversion
        let before = validate_standard_compliance(&doc, StandardFormat::PdfA1a);
        assert!(!before.is_compliant);

        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfA1a,
            ..Default::default()
        };
        convert_to_standard(&mut doc, &cfg).expect("convert pdf/a-1a");

        let after = validate_standard_compliance(&doc, StandardFormat::PdfA1a);
        assert!(after.is_compliant, "checks: {:?}", after.checks);
    }

    #[test]
    fn test_combined_pdfa_and_pdfua_compliance() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfA2b,
            ..Default::default()
        };
        convert_to_pdfa_and_pdfua(&mut doc, &cfg, "Dual Standard Report", "en-US")
            .expect("convert pdf/a + pdf/ua");

        let val = validate_pdfa_and_pdfua(&doc, StandardFormat::PdfA2b);
        assert!(val.is_compliant, "checks: {:?}", val.checks);
    }

    #[test]
    fn test_pdfx1a_conversion() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfX1a,
            icc_profile: StandardIccProfile::USWebCoatedSWOP,
            remove_javascript: false,
            remove_encryption: true,
            convert_colors_to_cmyk: true,
            embed_output_intent: true,
            embed_xmp_metadata: true,
        };

        let report = convert_to_standard(&mut doc, &cfg).expect("pdf/x conversion");
        assert!(report.is_success);
        assert_eq!(doc.version, (1, 4));

        let val = validate_standard_compliance(&doc, StandardFormat::PdfX1a);
        assert!(val.is_compliant);
    }

    #[test]
    fn test_convert_to_pdfa_rejects_encrypted_document() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (Secret) Tj ET".to_vec(),
        );
        ravpdf_crypto::encrypt_document(
            &mut doc,
            "user",
            "owner",
            ravpdf_crypto::Permissions::all_permitted(),
        )
        .expect("encrypt");

        let cfg = StandardConversionConfig {
            target: StandardFormat::PdfA1b,
            ..Default::default()
        };
        assert!(convert_to_standard(&mut doc, &cfg).is_err());
        assert!(doc.trailer.contains_key("Encrypt"));
    }
}
