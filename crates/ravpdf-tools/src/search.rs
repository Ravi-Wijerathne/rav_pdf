//! Document Search, Multi-File Search, Proximity Search, Full-Text Indexing, and Find/Replace.
//!
//! Traceability: FR-34.1 - FR-34.8, FR-04.8, FR-37.2 (ravpdf extract-text).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::lexer::{Lexer, Token};
use ravpdf_core::object::Object;
use ravpdf_core::outline::{get_document_bookmarks, Bookmark};
use ravpdf_core::FontEncodingInfo;
use ravpdf_forms::get_form_fields;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::comments::get_document_comments;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    pub page_index: usize,
    pub match_text: String,
    pub context_snippet: String,
}

/// Source kind returned by [`search_document_all_sources`] (FR-34.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchSource {
    PageText,
    Bookmark,
    Annotation,
    FormField,
}

/// Unified search match covering page text, bookmarks, annotations, and form fields (FR-34.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtendedSearchMatch {
    pub source: SearchSource,
    pub page_index: Option<usize>,
    pub label: String,
    pub match_text: String,
    pub context_snippet: String,
}

/// Search match originating from a folder-wide PDF search (FR-34.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSearchMatch {
    pub path: PathBuf,
    pub match_info: SearchMatch,
}

/// Result from proximity word-distance search (FR-34.5).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProximityMatch {
    pub page_index: usize,
    pub word_distance: usize,
    pub context_snippet: String,
}

/// Single document/page hit from a [`FullTextIndex`] query (FR-34.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSearchHit {
    pub doc_id: String,
    pub page_index: usize,
}

/// Serializable inverted full-text catalog index for large PDF collections (FR-34.6).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FullTextIndex {
    pub documents: Vec<String>,
    pub postings: BTreeMap<String, Vec<(usize, usize)>>,
}

impl FullTextIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Indexes all extracted text pages from `doc` under `doc_id` in parallel using Rayon (FR-34.6, NFR-01.9).
    pub fn add_document(&mut self, doc_id: impl Into<String>, doc: &PdfDocument) -> Result<()> {
        use rayon::prelude::*;

        let doc_idx = self.documents.len();
        self.documents.push(doc_id.into());
        let page_ids = doc.page_ids();
        let page_terms: Vec<(usize, BTreeSet<String>)> = (0..page_ids.len())
            .into_par_iter()
            .filter_map(|page_idx| {
                let text = extract_page_text_with_ids(doc, &page_ids, page_idx).ok()?;
                let mut seen_terms = BTreeSet::new();
                for (word, _, _) in tokenize_words(&text) {
                    seen_terms.insert(word.to_lowercase());
                }
                Some((page_idx, seen_terms))
            })
            .collect();
        for (page_idx, terms) in page_terms {
            for norm in terms {
                self.postings
                    .entry(norm)
                    .or_default()
                    .push((doc_idx, page_idx));
            }
        }
        Ok(())
    }

    /// Executes an AND-conjunctive case-insensitive query across indexed documents.
    pub fn search(&self, query: &str) -> Vec<IndexSearchHit> {
        let terms: Vec<String> = tokenize_words(query)
            .into_iter()
            .map(|(w, _, _)| w.to_lowercase())
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut iter = terms.iter();
        let first = iter.next().unwrap();
        let Some(first_list) = self.postings.get(first) else {
            return Vec::new();
        };
        let mut acc: BTreeSet<(usize, usize)> = first_list.iter().copied().collect();
        for term in iter {
            let Some(list) = self.postings.get(term) else {
                return Vec::new();
            };
            let set: BTreeSet<(usize, usize)> = list.iter().copied().collect();
            acc = acc.intersection(&set).copied().collect();
            if acc.is_empty() {
                return Vec::new();
            }
        }
        acc.into_iter()
            .filter_map(|(doc_idx, page_index)| {
                self.documents.get(doc_idx).map(|doc_id| IndexSearchHit {
                    doc_id: doc_id.clone(),
                    page_index,
                })
            })
            .collect()
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(self)
            .map_err(|e| PdfError::InvalidStructure(format!("Index serialize error: {}", e)))
    }

    pub fn from_json(json: &str) -> Result<Self> {
        serde_json::from_str(json)
            .map_err(|e| PdfError::InvalidStructure(format!("Index deserialize error: {}", e)))
    }
}

/// Extracts all legible text from a single page's content stream.
pub fn extract_page_text(doc: &PdfDocument, page_index: usize) -> Result<String> {
    let page_ids = doc.page_ids();
    extract_page_text_with_ids(doc, &page_ids, page_index)
}

/// Extracts text using a precomputed `page_ids` slice, avoiding O(N^2) `/Pages` tree walks (NFR-01.9).
pub fn extract_page_text_with_ids(
    doc: &PdfDocument,
    page_ids: &[ravpdf_core::object::ObjectId],
    page_index: usize,
) -> Result<String> {
    let Some(page) = doc.get_page_from_ids(page_ids, page_index) else {
        return Ok(String::new());
    };
    let content_bytes = doc.get_page_content_for_page(&page).unwrap_or_default();
    if content_bytes.is_empty() {
        return Ok(String::new());
    }

    let fonts = FontEncodingInfo::load_page_fonts(doc, page.resources.as_ref());

    let mut lexer = Lexer::new(&content_bytes);
    let mut page_text = String::new();
    let mut last_was_text = false;
    let mut array_depth: usize = 0;
    let mut cur_font = String::new();
    let mut operands: Vec<Token> = Vec::new();

    while let Ok(token) = lexer.next_token() {
        match token {
            Token::Eof => break,
            Token::Keyword(kw) => {
                match kw.as_str() {
                    "Tf" => {
                        if operands.len() >= 2 {
                            if let Token::Name(ref name) = operands[operands.len() - 2] {
                                cur_font = name.clone();
                            }
                        }
                    }
                    "T*" | "ET" => {
                        page_text.push('\n');
                        last_was_text = false;
                    }
                    _ => {}
                }
                operands.clear();
            }
            Token::StringLiteral(bytes) => {
                let font_key = cur_font.strip_prefix('/').unwrap_or(&cur_font);
                let s = if let Some(info) = fonts.get(font_key) {
                    info.decode_string(&bytes)
                } else {
                    FontEncodingInfo::default().decode_string(&bytes)
                };
                if !page_text.is_empty() && !last_was_text {
                    page_text.push(' ');
                }
                page_text.push_str(&s);
                last_was_text = true;
                operands.push(Token::StringLiteral(bytes));
            }
            Token::HexString(bytes) => {
                let font_key = cur_font.strip_prefix('/').unwrap_or(&cur_font);
                let s = if let Some(info) = fonts.get(font_key) {
                    info.decode_string(&bytes)
                } else {
                    FontEncodingInfo::default().decode_string(&bytes)
                };
                if !page_text.is_empty() && !last_was_text {
                    page_text.push(' ');
                }
                page_text.push_str(&s);
                last_was_text = true;
                operands.push(Token::HexString(bytes));
            }
            Token::ArrayOpen => {
                array_depth += 1;
                operands.push(Token::ArrayOpen);
                last_was_text = false;
            }
            Token::ArrayClose => {
                array_depth = array_depth.saturating_sub(1);
                operands.push(Token::ArrayClose);
                last_was_text = false;
            }
            Token::Integer(n) => {
                operands.push(Token::Integer(n));
                if array_depth == 0 {
                    last_was_text = false;
                }
            }
            Token::Real(r) => {
                operands.push(Token::Real(r));
                if array_depth == 0 {
                    last_was_text = false;
                }
            }
            other => {
                operands.push(other);
                last_was_text = false;
            }
        }
    }

    Ok(page_text.trim().to_string())
}

/// Extracts all text across the entire document in parallel (NFR-01.9).
pub fn extract_all_text(doc: &PdfDocument) -> Result<String> {
    use rayon::prelude::*;

    let page_ids = doc.page_ids();
    let pages: Vec<String> = (0..page_ids.len())
        .into_par_iter()
        .map(|i| extract_page_text_with_ids(doc, &page_ids, i).unwrap_or_default())
        .collect();

    let mut full_doc_text = String::new();
    for page_text in pages {
        if !page_text.is_empty() {
            if !full_doc_text.is_empty() {
                full_doc_text.push_str("\n\n--- Page Break ---\n\n");
            }
            full_doc_text.push_str(&page_text);
        }
    }

    Ok(full_doc_text)
}

fn make_context_snippet(text: &str, match_start: usize, match_end: usize) -> String {
    let mut start = match_start.saturating_sub(30);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = match_end.saturating_add(30).min(text.len());
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    format!("...{}...", &text[start..end])
}

fn tokenize_words(text: &str) -> Vec<(&str, usize, usize)> {
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            words.push((&text[s..idx], s, idx));
        }
    }
    if let Some(s) = start {
        words.push((&text[s..], s, text.len()));
    }
    words
}

/// Builds a regex with case-sensitive and whole-word options.
pub fn build_search_regex(
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<Regex> {
    let mut pattern_str = if is_regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };

    if whole_word {
        pattern_str = format!(r"\b{}\b", pattern_str);
    }

    if !case_sensitive {
        pattern_str = format!("(?i){}", pattern_str);
    }

    Regex::new(&pattern_str)
        .map_err(|e| PdfError::ParseError(format!("Invalid search regex: {}", e)))
}

/// Searches for occurrences of a string or regular expression across all document pages
/// in parallel using Rayon, with optional whole-word matching (FR-34.1, FR-34.2, NFR-01.9).
pub fn search_document_with_options(
    doc: &PdfDocument,
    pattern: &str,
    is_regex: bool,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<SearchMatch>> {
    use rayon::prelude::*;

    let regex = build_search_regex(pattern, case_sensitive, whole_word, is_regex)?;
    let page_ids = doc.page_ids();

    let per_page: Vec<Vec<SearchMatch>> = (0..page_ids.len())
        .into_par_iter()
        .map(|page_idx| {
            let Ok(text) = extract_page_text_with_ids(doc, &page_ids, page_idx) else {
                return Vec::new();
            };
            regex
                .find_iter(&text)
                .map(|mat| SearchMatch {
                    page_index: page_idx,
                    match_text: mat.as_str().to_string(),
                    context_snippet: make_context_snippet(&text, mat.start(), mat.end()),
                })
                .collect()
        })
        .collect();

    Ok(per_page.into_iter().flatten().collect())
}

/// Searches for occurrences of a string or regular expression across all document pages.
pub fn search_document(
    doc: &PdfDocument,
    pattern: &str,
    is_regex: bool,
    case_sensitive: bool,
) -> Result<Vec<SearchMatch>> {
    search_document_with_options(doc, pattern, is_regex, case_sensitive, false)
}

fn search_bookmarks_recursive(
    bookmarks: &[Bookmark],
    regex: &Regex,
    out: &mut Vec<ExtendedSearchMatch>,
) {
    for bm in bookmarks {
        for mat in regex.find_iter(&bm.title) {
            out.push(ExtendedSearchMatch {
                source: SearchSource::Bookmark,
                page_index: bm.page_index,
                label: bm.title.clone(),
                match_text: mat.as_str().to_string(),
                context_snippet: make_context_snippet(&bm.title, mat.start(), mat.end()),
            });
        }
        search_bookmarks_recursive(&bm.children, regex, out);
    }
}

/// Searches across page text, bookmarks, annotations/comments, and form field values (FR-34.4).
pub fn search_document_all_sources(
    doc: &PdfDocument,
    pattern: &str,
    is_regex: bool,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<ExtendedSearchMatch>> {
    let regex = build_search_regex(pattern, case_sensitive, whole_word, is_regex)?;
    let mut results = Vec::new();

    // 1. Page text
    for m in search_document_with_options(doc, pattern, is_regex, case_sensitive, whole_word)? {
        results.push(ExtendedSearchMatch {
            source: SearchSource::PageText,
            page_index: Some(m.page_index),
            label: format!("Page {}", m.page_index + 1),
            match_text: m.match_text,
            context_snippet: m.context_snippet,
        });
    }

    // 2. Bookmarks
    if let Ok(bookmarks) = get_document_bookmarks(doc) {
        search_bookmarks_recursive(&bookmarks, &regex, &mut results);
    }

    // 3. Annotations / Comments
    if let Ok(comments) = get_document_comments(doc) {
        for c in comments {
            for mat in regex.find_iter(&c.contents) {
                results.push(ExtendedSearchMatch {
                    source: SearchSource::Annotation,
                    page_index: Some(c.page_index),
                    label: format!("{} ({})", c.comment_type, c.author),
                    match_text: mat.as_str().to_string(),
                    context_snippet: make_context_snippet(&c.contents, mat.start(), mat.end()),
                });
            }
        }
    }

    // 4. Form fields (name + value)
    if let Ok(fields) = get_form_fields(doc) {
        for f in fields {
            if let Some(ref val) = f.value {
                for mat in regex.find_iter(val) {
                    results.push(ExtendedSearchMatch {
                        source: SearchSource::FormField,
                        page_index: None,
                        label: f.name.clone(),
                        match_text: mat.as_str().to_string(),
                        context_snippet: make_context_snippet(val, mat.start(), mat.end()),
                    });
                }
            }
        }
    }

    Ok(results)
}

fn collect_pdf_files(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = std::fs::read_dir(dir)?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                collect_pdf_files(&path, true, out)?;
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Searches across all `.pdf` files in a folder (optionally recursively) (FR-34.3).
pub fn search_folder(
    dir: impl AsRef<Path>,
    recursive: bool,
    pattern: &str,
    is_regex: bool,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<FolderSearchMatch>> {
    let root = dir.as_ref();
    if !root.is_dir() {
        return Err(PdfError::InvalidStructure(format!(
            "Search directory does not exist or is not a folder: {}",
            root.display()
        )));
    }
    // Validate regex upfront even if folder is empty
    let _ = build_search_regex(pattern, case_sensitive, whole_word, is_regex)?;

    let mut files = Vec::new();
    collect_pdf_files(root, recursive, &mut files)?;
    files.sort();

    let mut results = Vec::new();
    for path in files {
        match PdfDocument::load_from_file(&path) {
            Ok(doc) => {
                if let Ok(matches) = search_document_with_options(
                    &doc,
                    pattern,
                    is_regex,
                    case_sensitive,
                    whole_word,
                ) {
                    for match_info in matches {
                        results.push(FolderSearchMatch {
                            path: path.clone(),
                            match_info,
                        });
                    }
                }
            }
            Err(err) => {
                tracing::warn!(
                    "Skipping unreadable PDF during folder search ({}): {}",
                    path.display(),
                    err
                );
            }
        }
    }
    Ok(results)
}

/// Builds a [`FullTextIndex`] across all `.pdf` files in a directory (FR-34.6).
pub fn build_folder_index(dir: impl AsRef<Path>, recursive: bool) -> Result<FullTextIndex> {
    let root = dir.as_ref();
    if !root.is_dir() {
        return Err(PdfError::InvalidStructure(format!(
            "Index directory does not exist or is not a folder: {}",
            root.display()
        )));
    }
    let mut files = Vec::new();
    collect_pdf_files(root, recursive, &mut files)?;
    files.sort();

    let mut index = FullTextIndex::new();
    for path in files {
        match PdfDocument::load_from_file(&path) {
            Ok(doc) => {
                index.add_document(path.to_string_lossy().into_owned(), &doc)?;
            }
            Err(err) => {
                tracing::warn!(
                    "Skipping unreadable PDF during indexing ({}): {}",
                    path.display(),
                    err
                );
            }
        }
    }
    Ok(index)
}

/// Finds occurrences where `term_a` and `term_b` appear within `max_word_distance` words of each other (FR-34.5).
pub fn search_proximity(
    doc: &PdfDocument,
    term_a: &str,
    term_b: &str,
    max_word_distance: usize,
    case_sensitive: bool,
) -> Result<Vec<ProximityMatch>> {
    let a = term_a.trim();
    let b = term_b.trim();
    if a.is_empty() || b.is_empty() {
        return Err(PdfError::ParseError(
            "Proximity search terms cannot be empty".into(),
        ));
    }

    let eq = |word: &str, target: &str| -> bool {
        if case_sensitive {
            word == target
        } else {
            word.eq_ignore_ascii_case(target)
        }
    };

    let mut results = Vec::new();
    for page_idx in 0..doc.page_count() {
        let text = extract_page_text(doc, page_idx)?;
        let words = tokenize_words(&text);
        let pos_a: Vec<usize> = words
            .iter()
            .enumerate()
            .filter_map(|(i, &(w, _, _))| if eq(w, a) { Some(i) } else { None })
            .collect();
        let pos_b: Vec<usize> = words
            .iter()
            .enumerate()
            .filter_map(|(i, &(w, _, _))| if eq(w, b) { Some(i) } else { None })
            .collect();

        for &ia in &pos_a {
            for &ib in &pos_b {
                if ia == ib {
                    continue;
                }
                let dist = ia.abs_diff(ib);
                if dist <= max_word_distance {
                    let lo = ia.min(ib);
                    let hi = ia.max(ib);
                    let start = words[lo].1;
                    let end = words[hi].2;
                    results.push(ProximityMatch {
                        page_index: page_idx,
                        word_distance: dist,
                        context_snippet: make_context_snippet(&text, start, end),
                    });
                }
            }
        }
    }
    Ok(results)
}

/// Replaces occurrences of a search pattern with replacement text on a specific page.
///
/// Returns the number of replacements made.
/// Conforms to ISO 32000-1 Section 7.3.4. Traceability: FR-04.8, FR-34.7.
pub fn find_and_replace_page(
    doc: &mut PdfDocument,
    page_index: usize,
    pattern: &str,
    replacement: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<usize> {
    let regex = build_search_regex(pattern, case_sensitive, whole_word, is_regex)?;

    let page = doc.get_page(page_index).ok_or_else(|| {
        PdfError::InvalidStructure(format!("Page index {} out of range", page_index))
    })?;

    let contents_ids = page.contents_ids;
    let mut total_replacements = 0;

    for content_id in contents_ids {
        if let Some(Object::Stream(ref mut stream)) = doc.objects.get_mut(&content_id) {
            let decoded = stream.decode()?;
            let (new_bytes, count) = replace_in_content_stream(&decoded, &regex, replacement);
            if count > 0 {
                total_replacements += count;
                stream.raw_data = new_bytes;
                let _ = stream.compress_flate();
                stream.update_length();
            }
        }
    }

    Ok(total_replacements)
}

/// Replaces occurrences of a search pattern with replacement text across all pages in the document.
///
/// Returns the total number of text replacements made.
/// Conforms to ISO 32000-1 Section 7.3.4. Traceability: FR-04.8, FR-34.7.
pub fn find_and_replace(
    doc: &mut PdfDocument,
    pattern: &str,
    replacement: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<usize> {
    let total_pages = doc.page_count();
    let mut grand_total = 0;

    for i in 0..total_pages {
        let count = find_and_replace_page(
            doc,
            i,
            pattern,
            replacement,
            case_sensitive,
            whole_word,
            is_regex,
        )?;
        grand_total += count;
    }

    Ok(grand_total)
}

fn replace_in_content_stream(data: &[u8], regex: &Regex, replacement: &str) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(data.len());
    let mut count = 0;
    let mut i = 0;

    while i < data.len() {
        let b = data[i];

        if b == b'%' {
            out.push(b);
            i += 1;
            while i < data.len() {
                let c = data[i];
                out.push(c);
                i += 1;
                if c == b'\r' || c == b'\n' {
                    break;
                }
            }
        } else if b == b'(' {
            let start = i;
            i += 1;
            let mut depth = 1;
            let mut escaped = false;
            while i < data.len() && depth > 0 {
                let c = data[i];
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == b'(' {
                    depth += 1;
                } else if c == b')' {
                    depth -= 1;
                }
                i += 1;
            }

            let end = i;
            let raw_inner = if end > start + 2 {
                &data[start + 1..end - 1]
            } else {
                &[]
            };

            let decoded_str = decode_pdf_string(raw_inner);
            let matches = regex.find_iter(&decoded_str).count();

            if matches > 0 {
                count += matches;
                let replaced = regex.replace_all(&decoded_str, replacement);
                let re_escaped = escape_pdf_string(&replaced);
                out.push(b'(');
                out.extend_from_slice(re_escaped.as_bytes());
                out.push(b')');
            } else {
                out.extend_from_slice(&data[start..end]);
            }
        } else if b == b'<' && i + 1 < data.len() && data[i + 1] != b'<' {
            let start = i;
            i += 1;
            while i < data.len() && data[i] != b'>' {
                i += 1;
            }
            if i < data.len() {
                i += 1;
            }
            let end = i;
            let raw_hex = if end > start + 2 {
                &data[start + 1..end - 1]
            } else {
                &[]
            };

            if let Some(decoded_bytes) = decode_hex_string(raw_hex) {
                let decoded_str = String::from_utf8_lossy(&decoded_bytes);
                let matches = regex.find_iter(&decoded_str).count();

                if matches > 0 {
                    count += matches;
                    let replaced = regex.replace_all(&decoded_str, replacement);
                    let re_escaped = escape_pdf_string(&replaced);
                    out.push(b'(');
                    out.extend_from_slice(re_escaped.as_bytes());
                    out.push(b')');
                } else {
                    out.extend_from_slice(&data[start..end]);
                }
            } else {
                out.extend_from_slice(&data[start..end]);
            }
        } else {
            out.push(b);
            i += 1;
        }
    }

    (out, count)
}

fn decode_pdf_string(raw: &[u8]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\\' && i + 1 < raw.len() {
            i += 1;
            match raw[i] {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'b' => out.push(0x08),
                b'f' => out.push(0x0C),
                b'(' => out.push(b'('),
                b')' => out.push(b')'),
                b'\\' => out.push(b'\\'),
                b'0'..=b'7' => {
                    let mut octal = (raw[i] - b'0') as u32;
                    let mut count = 1;
                    while count < 3 && i + 1 < raw.len() && (b'0'..=b'7').contains(&raw[i + 1]) {
                        i += 1;
                        octal = octal * 8 + (raw[i] - b'0') as u32;
                        count += 1;
                    }
                    out.push(octal as u8);
                }
                c => out.push(c),
            }
        } else {
            out.push(raw[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn escape_pdf_string(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len() + 10);
    for c in s.chars() {
        match c {
            '(' => escaped.push_str(r"\("),
            ')' => escaped.push_str(r"\)"),
            '\\' => escaped.push_str(r"\\"),
            '\r' => escaped.push_str(r"\r"),
            '\n' => escaped.push_str(r"\n"),
            '\t' => escaped.push_str(r"\t"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn decode_hex_string(raw: &[u8]) -> Option<Vec<u8>> {
    let mut hex_digits = Vec::new();
    for &b in raw {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b.is_ascii_hexdigit() {
            hex_digits.push(b);
        } else {
            return None;
        }
    }
    if hex_digits.len() % 2 != 0 {
        hex_digits.push(b'0');
    }
    let mut bytes = Vec::with_capacity(hex_digits.len() / 2);
    for chunk in hex_digits.chunks(2) {
        let hi = hex_char_to_val(chunk[0])?;
        let lo = hex_char_to_val(chunk[1])?;
        bytes.push((hi << 4) | lo);
    }
    Some(bytes)
}

fn hex_char_to_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ravpdf_annot::{add_annotation_to_page, Annotation, AnnotationType};
    use ravpdf_core::outline::add_bookmark;
    use ravpdf_forms::{add_form_field, FormField};

    #[test]
    fn test_find_and_replace_content_stream() {
        let mut doc = PdfDocument::new();
        let content = b"BT /F1 12 Tf 72 712 Td (Hello World) Tj ET".to_vec();
        doc.add_page_with_content(612.0, 792.0, content);

        let initial_text = extract_page_text(&doc, 0).expect("extract");
        assert_eq!(initial_text, "Hello World");

        let replaced = find_and_replace(&mut doc, "World", "RavPDF Developer", true, false, false)
            .expect("replace");

        assert_eq!(replaced, 1);
        let updated_text = extract_page_text(&doc, 0).expect("extract updated");
        assert_eq!(updated_text, "Hello RavPDF Developer");
    }

    #[test]
    fn test_search_multibyte_utf8_snippet_no_panic() {
        let mut doc = PdfDocument::new();
        let prefix = "é".repeat(25);
        let content = format!("BT /F1 12 Tf 72 720 Td ({}needle{}) Tj ET", prefix, prefix);
        doc.add_page_with_content(612.0, 792.0, content.into_bytes());

        let matches = search_document(&doc, "needle", false, true).expect("search utf8");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].context_snippet.contains("needle"));
    }

    #[test]
    fn test_tj_kerning_numbers_do_not_insert_spaces() {
        let mut doc = PdfDocument::new();
        let content =
            b"BT /F1 12 Tf 72 720 Td [(He) -20 (ll) 15.5 (o)] TJ 100 0 Td (World) Tj ET".to_vec();
        doc.add_page_with_content(612.0, 792.0, content);

        let text = extract_page_text(&doc, 0).expect("extract TJ text");
        assert_eq!(text, "Hello World");
    }

    #[test]
    fn test_search_document_with_options_whole_word() {
        let mut doc = PdfDocument::new();
        let content = b"BT /F1 12 Tf 72 720 Td (cat and catalog) Tj ET".to_vec();
        doc.add_page_with_content(612.0, 792.0, content);

        let substring_matches = search_document(&doc, "cat", false, true).expect("substring");
        assert_eq!(substring_matches.len(), 2);

        let whole_word_matches =
            search_document_with_options(&doc, "cat", false, true, true).expect("whole word");
        assert_eq!(whole_word_matches.len(), 1);
        assert_eq!(whole_word_matches[0].match_text, "cat");
    }

    #[test]
    fn test_search_all_sources_proximity_folder_and_index() {
        let mut doc = PdfDocument::new();
        doc.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (confidential contract signed today) Tj ET".to_vec(),
        );
        add_bookmark(&mut doc, "Confidential Summary", 0).expect("bookmark");
        let mut note = Annotation::new(AnnotationType::Text, [10.0, 10.0, 30.0, 30.0]);
        note.author = Some("Reviewer".into());
        note.contents = Some("Mark confidential section".into());
        add_annotation_to_page(&mut doc, 0, &note).expect("annot");
        let mut field = FormField::new_text("status", [50.0, 50.0, 150.0, 70.0]);
        field.value = Some("Confidential Draft".into());
        add_form_field(&mut doc, 0, &field).expect("field");

        let all = search_document_all_sources(&doc, "confidential", false, false, true)
            .expect("all sources");
        assert!(all.iter().any(|m| m.source == SearchSource::PageText));
        assert!(all.iter().any(|m| m.source == SearchSource::Bookmark));
        assert!(all.iter().any(|m| m.source == SearchSource::Annotation));
        assert!(all.iter().any(|m| m.source == SearchSource::FormField));

        let prox = search_proximity(&doc, "confidential", "signed", 2, false).expect("prox");
        assert_eq!(prox.len(), 1);
        assert_eq!(prox[0].word_distance, 2);
        assert!(search_proximity(&doc, "confidential", "signed", 1, false)
            .unwrap()
            .is_empty());

        // Folder search & full-text index round-trip
        let tmp_dir =
            std::env::temp_dir().join(format!("ravpdf_search_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let file_a = tmp_dir.join("a.pdf");
        std::fs::write(&file_a, doc.to_bytes().unwrap()).unwrap();

        let mut doc_b = PdfDocument::new();
        doc_b.add_page_with_content(
            612.0,
            792.0,
            b"BT /F1 12 Tf 72 720 Td (public appendix overview) Tj ET".to_vec(),
        );
        let file_b = tmp_dir.join("b.pdf");
        std::fs::write(&file_b, doc_b.to_bytes().unwrap()).unwrap();

        let folder_hits =
            search_folder(&tmp_dir, false, "appendix", false, false, true).expect("folder search");
        assert_eq!(folder_hits.len(), 1);
        assert_eq!(folder_hits[0].path, file_b);

        let idx = build_folder_index(&tmp_dir, false).expect("build index");
        let json = idx.to_json().expect("serialize index");
        let restored = FullTextIndex::from_json(&json).expect("deserialize index");
        let hits = restored.search("confidential signed");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].doc_id.ends_with("a.pdf"));
        assert!(restored.search("confidential appendix").is_empty());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
