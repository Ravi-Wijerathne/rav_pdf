# RavPDF — Deep SRS Gap Analysis (`docs/SRS.md` vs Actual Codebase)

> **Audit Scope:** All 9 workspace crates (~60k lines of Rust), `Cargo.toml` / `Cargo.lock`, `.github/workflows/*`, `README.md`, and repo-wide assets against [`docs/SRS.md`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/docs/SRS.md) v1.0.  
> **Note:** Read-only code inspection; `cargo test` was not executed to avoid modifying build artifacts. Every claim is verified against source code (not module names, docstrings, or README claims).

---

## 1. Executive Summary

Yes — **a substantial amount remains to be implemented**, and more importantly, **several features that appear "done" (because modules, CLI commands, and GUI dialogs exist) are actually partial, stubbed, faked, or critically broken**.

At a glance across the 37 functional areas (`FR-01`–`FR-37`):

| Status | Count | Meaning |
| :--- | :---: | :--- |
| **Fully Implemented** | **0 / 37** | No entire FR section satisfies every sub-requirement end-to-end without gaps or bugs |
| **Core Implemented (with gaps)** | **4 / 37** | `FR-09`, `FR-26`, `FR-29`, `FR-37` (real core logic, missing edge/secondary items) |
| **Partial (significant work left)** | **25 / 37** | `FR-01`–`FR-08`, `FR-10`–`FR-12`, `FR-15`–`FR-23`, `FR-25`, `FR-30`, `FR-33`–`FR-35` |
| **Mostly Stub / Fake / Missing** | **8 / 37** | `FR-13`, `FR-14`, `FR-24`, `FR-27`, `FR-28`, `FR-31`, `FR-32`, `FR-36` |

*(Note: `FR-15` has partial `sanitize_document` logic, while its headline area redaction is a visual-overlay stub.)*

### Headline Themes
1. **Security & Data-Loss Illusions (Fix First):** Fake area redaction, signature verification that ignores RSA checks and treats errors as `Valid`, non-standard AES-128/AES-256 with static IVs and plaintext owner password, `decrypt_document` that never verifies passwords, fake plaintext PKCS#12, merge/split/extract dropping `/Resources`/`/Annots`/boxes, broken in-place text replacement, and corrupt form flattening.
2. **Core Engine Gaps:** Missing `JPXDecode`/`Crypt` filters, zero PNG/TIFF predictors, dead-code color spaces (`cs`/`CS` is a no-op), fake grayscale axial/radial shadings, no Type 1/Type 3/CID shaping/CTL/bidi/CJK/14-std-fonts, no inline images/patterns/soft masks/transparency groups/dashes, no ObjStm/XRef-stream writer, no mmap I/O, no GPU or multi-threaded rendering.
3. **Hard-Missing Subsystems (Zero Real Implementation):** HTML/CSS-to-PDF, legacy `.doc`/`.xls`/`.ppt`, SVG/PS/EPS import, virtual Print-to-PDF driver, OS printing (Win32/CUPS/macOS), hardware scanning (TWAIN/ImageCapture/SANE), PKCS#11, RFC 3161 TSA, OCSP/CRL/TLS/HTTPS/proxy, SMTP/email workflows, trust store, real ICC CMM & `.icc` profiles, multimedia playback, 3D rendering/navigation, dynamic library (`.dll`/`.so`/`.dylib`) & WASM plugin runtimes, XFA forms, PDF/UA tag tree editor, PDF/A-1a/2a/2u/3a/4 & PDF/X-5, full-text catalog index, AccessKit screen reader, Fluent/gettext i18n, RTL UI, installers/packaging, SBOM, `LICENSE*` files, `criterion` benchmarks, and `proptest` tests.
4. **Linux `eframe` Build Trap:** [`Cargo.toml`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/Cargo.toml#L57) sets `eframe = { default-features = false, features = ["default_fonts", "glow"] }`, which silently disables `accesskit`, `x11`, `wayland`, `wgpu`, and `persistence`.

---

## 2. Critical P0 Bugs (Security, Data Loss & Silent Corruption)

These should be fixed **before** adding any new features because the codebase currently reports success while compromising security or destroying document content:

| # | Area | Severity | File & Line | Actual Defect |
| :- | :--- | :---: | :--- | :--- |
| 1 | Signature RSA bypass | **CRITICAL** | [`cms.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/cms.rs#L247-L263) | `rsa_sig_verified` is computed and then ignored — `is_valid: true` is returned whenever `messageDigest` matches document SHA-256 (forged signatures pass as valid!). |
| 2 | Invalid sigs marked `Valid` | **CRITICAL** | [`signatures.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/signatures.rs#L381-L393) | When `verify_cms_signed_data` returns `Err` or `file_bytes` is `None`, `validate_signature` returns `SignatureStatus::Valid`. |
| 3 | Fake area redaction | **CRITICAL** | [`redact.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/redact.rs#L135-L247) | `redact_page_area*` / `apply_batch_redactions` only draw an opaque box + overlay text on top. Underlying text operators, image pixels, and metadata remain 100% intact and extractable. |
| 4 | Broken, non-standard encryption | **CRITICAL** | [`lib.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/lib.rs#L53-L143), [`standard.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/standard.rs#L63-L103) | Static IVs (`[0x5A;16]`, `[0x3C;16]`), hardcoded file IDs, AES-128 stores **plaintext padded owner password** in `/O`, 1 MD5 round instead of 50, missing `/CF`/`/CFM /AESV2`, proprietary AES-256 R6 derivation (unreadable by Acrobat/qpdf/etc.), strings never encrypted. |
| 5 | `decrypt_document` bypass | **CRITICAL** | [`lib.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/lib.rs#L149-L235) | Never verifies user or owner password, swallows decryption errors (`if let Ok`), deletes `/Encrypt`, returns `Ok(())` leaving encrypted garbage. |
| 6 | Fake plaintext PKCS#12 | **CRITICAL** | [`digital_id.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/digital_id.rs#L156-L210) | Custom ASN.1 wrapper storing unencrypted `private_key_der` + unsalted `SHA-256(password)`. Cannot load real RFC 7292 `.p12`/`.pfx` files. |
| 7 | Co-signing invalidated | **HIGH** | [`signatures.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/signatures.rs#L358-L362), [`signatures.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-crypto/src/signatures.rs#L743) | Signing uses full rewrite (`doc.to_bytes()?`) instead of `save_incremental()`, invalidating prior signatures; validation also rejects any `o2 + l2 < total_len`, breaking legitimate incremental/co-signed PDFs. |
| 8 | PDF/A strips `/Encrypt` blindly | **HIGH** | [`standards.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/standards.rs#L200-L203) | Deletes `/Encrypt` from trailer without decrypting streams/strings, corrupting encrypted PDFs. |
| 9 | Merge / Split / Extract data loss | **HIGH** | [`combine.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-edit/src/combine.rs#L49), [`pages.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-edit/src/pages.rs#L224-L249) | Drops `/Resources` (fonts/images/ExtGState), `/Annots` (links/forms/comments), `/Rotate`, and non-`MediaBox` boxes. `insert_pages_from_document` / `replace_page` (`pages.rs:351-450`) fail to remap indirect refs inside `/Resources`/`/Annots`. |
| 10 | Text replacement corruption | **HIGH** | [`content.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-edit/src/content.rs#L577-L595) | Double-escapes replacement text and injects `Tf`/`rg` operators inside `TJ` arrays, producing invalid PDF content streams. |
| 11 | Form flattening corruption | **HIGH** | [`flatten.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-forms/src/flatten.rs#L45), [`flatten.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-forms/src/flatten.rs#L89) | Unescaped `(`, `)`, `\` in flattened content stream, `/F1` never registered, dangling `/Annots` refs left for empty-valued fields. |
| 12 | Broken `linearize` + batch no-op | **HIGH** | [`linearize.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/linearize.rs#L124-L202), [`batch.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/batch.rs#L268) | Writes ASCII fake hint stream and hardcodes `startxref\n0\n`; `batch.rs` executes `let _ = linearize_document(&doc)?;` and throws away the result. |
| 13 | UTF-8 slicing panics | **MEDIUM** | [`main.rs` (GUI)](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-gui/src/main.rs#L2157), [`search.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/search.rs#L155) | Raw byte slicing `&tab.title[..24]` and `&text[start..end]` panics on multibyte Unicode filenames/text. |
| 14 | GUI Save & Swallow bugs | **MEDIUM** | [`main.rs` (GUI)](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-gui/src/main.rs#L2009), [`main.rs` (GUI)](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-gui/src/main.rs#L2280), [`main.rs` (GUI)](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-gui/src/main.rs#L3303) | Toolbar Save button always opens Save As; `Ctrl+S` and File → Save swallow errors (`let _ = tab.save()`) and report `"Saved"`. |
| 15 | Missing `bookmark` dirty mark | **MEDIUM** | [`outline.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-core/src/outline.rs#L182) | `add_bookmark` never calls `doc.mark_dirty(...)`, so `save_incremental()` silently drops newly added bookmarks. |

---

## 3. Functional Requirements Audit (`FR-01` – `FR-37`)

### `FR-01`: PDF Viewing & Navigation — **Partial**
- **Implemented:** Single, Two-page Facing, Two-page Continuous, Continuous Scroll, Split-view (independent pages, same doc), Full-screen (`F11`/`Ctrl+L`/`Esc`), HiDPI scaling, multi-tab viewing, Bookmarks panel.
- **Partial / Bugs:**
  - `FR-01.1.1`: `render_page` swallows interpreter errors (`render/lib.rs:105`); content array parser drops Names/nested Arrays/Dicts/Bools/Nulls (`interpreter.rs:191`).
  - `FR-01.1.2`: Only bold/courier substring fallbacks (`interpreter.rs:1076-1095`); **no Times, oblique/italic, Symbol, ZapfDingbats, Type 1, Type 3, CFF/Type1C, or custom `/CIDToGIDMap`/`/W`/vertical CID**. `get_system_font` only checks 2 hardcoded macOS Arial paths (`interpreter.rs:1316-1337`).
  - `FR-01.1.3`: **No kerning (`scaled.kern`), ligatures, HarfBuzz/CTL, bidi, vertical CJK, or bundled CJK font**. `font_px_scale` ignores `ctm`/`text_matrix` scale/rotation (`interpreter.rs:1104`).
  - `FR-01.1.4`: **`cs`/`CS` are empty no-ops** (`interpreter.rs:322`), making `CalGray`, `CalRGB`, `Lab`, and `Separation` in `color.rs` unreachable dead code. **`ICCBased`, `Indexed`, `DeviceN`, `Pattern` missing**.
  - `FR-01.1.5`: 15 blend modes exist (`interpreter.rs:929-947`), but **no `/SMask`, transparency groups (`/Group`), `/AIS`, `/OP`/`/op`, or blend mode on text**.
  - `FR-01.1.6`: **Missing `d` (dash pattern)**, `i` (flatness), `ri` (rendering intent); hairlines clamped to `0.1` (`interpreter.rs:247`).
  - `FR-01.1.7`: **Patterns & shadings Types 1, 4, 5, 6, 7 missing**; Axial (Type 2) & Radial (Type 3) **hardcode grayscale stops `[240, 50]`** (`interpreter.rs:1004-1005`).
  - Inline images (`BI`/`ID`/`EI`): **Missing**. Form XObjects don't clip to `/BBox`, leak resources/fonts to parent, lack recursion limit (`interpreter.rs:872-897`). OCG nesting bug prematurely reveals hidden blocks (`interpreter.rs:625`); `toggle_layer_visibility` cannot enable default-OFF layers (`tab.rs:444-455`). Annotation renderer passes no `doc` ref and ignores `/BBox`/`/Matrix`/`/AP /N` subdicts (`annotation.rs:72`).
  - `FR-01.2.3`: **No drag-and-drop page reordering** in thumbnails or Organize Grid.
  - `FR-01.2.5`: `OpenFile`, `SubmitForm`, `ResetForm` link clicks in GUI only set `status_message` (`main.rs:7184,7202,7210`).
  - `FR-01.2.6`–`1.2.7`: Inline page box only (no Go to Page modal); keyboard/bookmark/thumbnail/link/search nav bypass `record_page_navigation()`.
  - `FR-01.3.1`–`1.3.4`: Zoom **lower bound clamped to 10% (not 1%)** (`main.rs:2068,3478,6723,8124`); `Ctrl+0`/`Ctrl+9` advertised in menus but unbound; Actual Size doesn't update `target_zoom` so it springs back (`main.rs:2681`); View → Rotate mutates PDF file instead of setting `tab.rotation` (`main.rs:2799-2810`).
  - `FR-01.4.2`–`1.4.3`: **No tab drag-reorder or tear-off new windows**; tabs show filename only (never `/Title`).

### `FR-02`: PDF Creation & Generation — **Partial**
- **Implemented:** Blank pages (`ravpdf-edit/src/pages.rs:11`), Markdown-to-PDF (`create.rs:344-592`, lacks numbered lists despite docstring).
- **Partial / Missing:** No configurable blank size in GUI; **no virtual Print-to-PDF driver (`FR-02.2`)**; no general-purpose vector drawing API (`FR-02.3`); image-to-PDF converts everything to RGB8 FlateDecode dropping JPEG/alpha/CMYK/DPI (`create.rs:80`); text-to-PDF hardcodes Helvetica (`create.rs:303`); **no HTML/CSS rendering engine (`FR-02.6`)**; no direct PDF/A/X creation (`FR-02.7`); linearization broken (`FR-02.8`).

### `FR-03`: Format Conversion (Import / Export) — **Partial**
- **Missing:** Binary `.doc`, `.xls`, `.ppt` import; **HTML/CSS → PDF**; **SVG → PDF**; **PS/EPS → PDF**; **TIFF/BMP/WebP PDF export**; configurable text encoding (`FR-03.2.5`, UTF-8 only); selected page ranges for Office exports (`FR-03.2.9`).
- **Partial:**
  - `office.rs` OOXML import (`.docx`/`.xlsx`/`.pptx`) ignores `Event::Empty` (`<w:b/>`, `<w:i/>`, `<w:sz/>`, `<w:pStyle/>`, `<p:ph type="title"/>`), styles/images/masters/extra sheets/charts; **cannot read back its own `export_pdf_to_xlsx` output** (`t="inlineStr"` ignored).
  - Office exports emit bare unstyled text lines (`.docx`), triple-space-split `Sheet1` wrapping col 27 back to `A` (`.xlsx`), flat bullet slides (`.pptx`).
  - GUI does **not** expose DOCX/XLSX/PPTX import or export (CLI/library-only).
  - RTF import strips all formatting/escapes to plain text (`export.rs:484-548`); RTF export hardcodes Arial/Courier and breaks Unicode `>32767` (`export.rs:476`).
  - HTML export uses generic CSS, heuristic headings, and dumps links at bottom of page (`export.rs:285,303`).
  - PostScript export exists only in `print.rs:463` (not `export.rs`).

### `FR-04`: Text Editing — **Partial**
- **Implemented:** Adding new formatted text blocks (`content.rs:617-848`), GUI text selection + Copy, Find & Replace dialog.
- **Partial / Missing:**
  - In-place edit bugs (`content.rs:577-595` double-escape + corrupt `TJ`); `extract_page_text_spans` ignores `cm`, rotation, `TJ` kerning; `ensure_font_registered` only maps 6 fonts (`Helvetica-BoldOblique`, `Times-Italic`, etc. fall back to `Helvetica`); no text reflow on edit (`FR-04.2`); no paragraph indentation (`FR-04.4`).
  - **Missing:** On-canvas in-place typing, Cut (`Ctrl+X`) / Paste (`Ctrl+V`), **Undo/Redo stack (`FR-04.11` — zero undo/redo in engine or GUI)**, **spell checking & dictionaries (`FR-04.9`)**, **bidi / vertical CJK editing (`FR-04.10`)**, Shift+Arrow / triple-click selection.
  - Font matching (`FR-04.12`, `content.rs:97-194`) is substring-only against 14 std fonts (bugs on `"Helvetica-Foo"` & `"Times-Bold"`).

### `FR-05`: Image Editing — **Partial**
- **Implemented:** Alignment guide/snapping math (`image_edit.rs:735-841`), dialog-driven transform/crop/flip/rotate/opacity/replace/delete/z-order.
- **Partial / Missing:** **No SVG insert (`FR-05.1`)**; insert/replace force FlateDecode RGB8 (violates `FR-05.12`); `delete_page_image` leaves XObject in `/Resources` and uses fragile line-based `q..Q` split; `transform_page_image` rotates around corner instead of center and resets `flip_h`/`flip_v`; `reorder_page_image` stops at first content stream (`image_edit.rs:723`); **no interactive on-canvas resize/rotate/crop handles in GUI**.

### `FR-06`: Page Management — **Partial**
- **Implemented:** Blank insert, rotate, all 5 page boxes (`MediaBox`/`CropBox`/`BleedBox`/`TrimBox`/`ArtBox`), page labels (all 5 ISO styles; flat number tree only), Organize Grid.
- **Partial / Bugs:** `extract_pages` drops `/Resources`, `/Annots`, `/Rotate`, other boxes (`pages.rs:224-249`); `insert_pages_from_document`/`replace_page` don't remap indirect refs (`pages.rs:351-450`, and are CLI-only — missing from GUI); `duplicate_page` shallow-copies `/Resources` & `/Annots`; `reorder_pages` doesn't check duplicates (`pages.rs:189-221`); **no drag-drop reorder in GUI**.

### `FR-07`: Merge, Split & Combine — **Partial**
- **Critical bug:** `merge_documents` drops `/Resources`, `/Annots`, `/Rotate`, boxes (`combine.rs:49`); flattens nested bookmarks (`combine.rs:56-59`); drops links & form fields (`FR-07.7`).
- **Missing:** Merging non-PDFs (`FR-07.2`), drag-drop reorder before merge (`FR-07.3`), bookmark/size split in GUI (`FR-07.4`), custom output naming templates (`FR-07.6`).

### `FR-08`: Annotation & Markup Tools — **Partial**
- **Implemented:** Callout (`stamps.rs:451`), Typewriter (`stamps.rs:681`).
- **Partial / Missing:** StickyNote lacks `/Popup`, `/Open`, `/Name`; FreeText & text markups (`Highlight`/`Underline`/`StrikeOut`/`Squiggly`) lack `/QuadPoints` and `/AP /N`; **`Caret` (`FR-08.2.5`) & `Replace Text` (`FR-08.2.6`) missing**; **threaded replies (`FR-08.3.2`), statuses (`FR-08.3.3`), filter/sort (`FR-08.3.4`–`3.5`), annotation FDF (`FR-08.3.6`), print-with-annotations (`FR-08.3.7`), PDF summary (`FR-08.3.8`) missing**; XFDF drops `squiggly` on import (`annotation.rs:842-854`) and uses string slicing instead of `quick-xml`; GUI `toggle lock` hardcodes `true` (`main.rs:16067`).

### `FR-09`: Drawing & Shape Tools — **Core Implemented (with gaps)**
- **Implemented:** Freehand ink w/ Catmull-Rom smoothing, rectangles, ellipses, polygons, polylines, cloudy borders, opacity, lock flag.
- **Partial / Bugs:** Whole-stroke eraser only (ignores lock bit 128, `drawing.rs:340-496`); `ROpenArrow`/`RClosedArrow` unrendered (`drawing.rs:1330-1452`); `Beveled`/`Inset`/`Underline` borders unrendered; no persistent connector graph (`FR-09.10`); GUI paints 8 resize handles without drag hit-testing (`main.rs:7243-7249`).

### `FR-10`: Stamps — **Partial**
- **Implemented:** All 12 standard business stamps + all 4 Sign Here stamps (`stamps.rs:23-40`).
- **Partial / Stub:** Dynamic stamp only populates if caller passes `Some(date)` (UTC only); **`Custom` stamp renders text banner only — no PNG/JPEG/PDF import (`FR-10.4`)**; **no user-defined categories (`FR-10.5`)**; rotation clips `/BBox`/`/Rect` and no post-creation rotate updater (`FR-10.6`); popup note lacks `/Popup` object (`FR-10.7`).

### `FR-11`: Forms & Interactive Fields — **Partial** (many stubs)
- **Partial / Bugs:** Text fields lack rich text (`/RV`); `CheckboxStyle` never written to `/MK /CA` or `/AP` (`field.rs:436-625`); radio buttons lack parent `/Kids` group (breaks mutual exclusivity, `field.rs:750-805`); list box can't store multi-select array; push button has no `/A` action (and empty click handler in GUI `main.rs:7031-7033`); **`Barcode` (`FR-11.1.8`) serializes as plain `/FT /Tx` and GUI hardcodes `"[QR-Code]"`**; `hidden` flag missing (`FR-11.2.6`); `from_dictionary` drops `/DA`/`/MK`; `flatten_form` corrupts streams/leaves dangling refs; `duplicate_form_field` doesn't share parent field.
- **Stubs / Missing:** Validation masks, calculation scripts, format scripts (`FR-11.2.3`–`2.5`) store raw JS strings only (no mask builders/sum/avg/min/max helpers); `Structure`/`Manual` tab order are no-ops (`taborder.rs:14-140`); auto-detect lacks vector line/box detection (`autodetect.rs:20-112`); data import/export has `Json` instead of `Txt`, CSV reads only 1 data row (`data.rs:199-219`), FDF/XFDF parsers are fragile; **distribute/collect (`FR-11.3.3`) missing**; **XFA (SRS §3.2) completely missing**.

### `FR-12`: JavaScript Engine — **Partial**
- Uses real `boa_engine`, ~1,300 lines of dead legacy evaluator left in [`js.rs`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/crates/ravpdf-tools/src/js.rs#L675-L1940).
- **Bugs / Gaps:** Defines `var this_doc` instead of binding `this` (`js.rs:447`); `color`, `util.printf`, `global`, `AFPercent_Format`, `AFRange_Validate` are **missing from Boa** (only exist in dead legacy code!); `getField` exposes only `{ value }`; `app.alert`/`response`/`beep` are record-only stubs with swapped param order; `submissions`/`mails` are never copied back from Boa (`js.rs:558-629`); untouched fields overwritten with `{"String": ...}`; metadata interpolated unescaped into JS; `sync_from_document` never loads `/AA` scripts; **no close/save/print/focus/blur/mouse/keystroke/page-open/page-close events**; **no execution timeout, loop limit, or memory cap**; `js_enabled` isn't wired in GUI/CLI.

### `FR-13`: Digital Signatures — **Stub / Critically Broken**
- See P0 bugs #1, #2, #6, #7 above.
- **Missing:** Real PKCS#12 parsing, cert chain/trust/expiration/keyUsage checks, **PAdES B-B/B-T/B-LT/B-LTA**, **CAdES** (`signingCertificateV2`, `/ETSI.CAdES.detached`), **real LTV** (`embed_document_security_store` passes empty CRLs/OCSPs and omits `/VRI`), **RFC 3161 TSA**, **visible `/AP` signature appearances** (nothing renders signatures), **trust store**, **PKCS#11 hardware tokens**.

### `FR-14`: Encryption & Password Protection — **Stub / Critically Broken**
- See P0 bugs #4, #5 above.
- **Missing:** **RC4 128-bit (`FR-14.6`)**, **RC4 40-bit (`FR-14.7`)**, **certificate-based public-key encryption (`FR-14.8`)**, permission enforcement anywhere (`can_*` unused), GUI `decrypt`/remove-security, accurate security indicator (GUI hardcodes `"AES-128 Encrypted"` at `main.rs:5013`).  
  *(SRS erratum noted: `docs/SRS.md:761` says AES-128 is "Revision 5", but ISO 32000-1 Table 21 defines AES-128 `V=4` as **Revision 4**; code correctly writes `R=4`.)*

### `FR-15`: Redaction — **Stub (Critical Security Flaw)**
- See P0 bug #3 above.
- `redact_pattern` runs raw regex on decoded bytes (ignores CMaps/`TJ`/XObjects/annotations/metadata).
- `sanitize_document` (`redact.rs:250-371`) covers metadata & annotations, partially covers attachments/bookmarks/JS, and **misses 4 of 9 items: hidden text, embedded search indexes, hidden layers (OCGs), overlapping objects**.
- No persistent `/Redact` annot staging, no CLI/library irreversibility gate, **no `FR-15.7` block on signing with pending redactions**.

### `FR-16`: OCR — **Partial**
- Tier 1 calls Tesseract CLI if installed (no `.traineddata` check, no OSD rotation, unvalidated DPI, `/F1` Helvetica cannot encode non-Latin text).
- Tier 2 fallback (`ocr.rs:511-1219`) is a **toy topological-hole classifier** (~22 Latin chars, `'文'`/`'一'` CJK placeholders, hardcoded fake 0.80–0.98 confidences).
- `SearchableImageExact` is identical to `SearchableImage`; `EditableText` does **not** remove the bitmap; GUI offers only 8 of 38 languages and blocks UI synchronously with no uncertain-word highlights.

### `FR-17`: Document Comparison — **Partial**
- Compares only 3 `/Info` fields + unordered `HashSet` line diff (misses reordering, duplicates, shifted pages).
- Only 2 of 6 categories (text add/del; **no text mod, image, formatting, or annotation diffs**).
- **No side-by-side synced view**, no change-type filters, **no Reports/Presentations/Scanned-pixel/Auto modes**, PDF report is Markdown summary (not annotated source PDF) and is CLI-only.

### `FR-18`: Headers, Footers, Watermarks & Bates — **Partial**
- Header/Footer: cumulative `Td` bug (`header_footer.rs:86-117`), hardcoded Helvetica, no odd/even/ranges, no update/remove.
- Watermark: unescaped text, hardcoded font/color/center, **no image watermark, behind/front, ranges, update/remove, print/screen flags**.
- Bates: single doc only, hardcoded bottom-right position, **no 6 positions, no continuous multi-doc batch numbering**.

### `FR-19`: Bookmarks & TOC — **Partial**
- Tree display + root-level `/Fit` create + naive `font_size >= 14.0` auto-gen (ignores `StructTreeRoot`/CMaps/`Tm`).
- **Missing:** Edit title/style/color, drag-drop reorder/nest, delete, non-`GoTo` actions (`URI`/`Launch`/`JavaScript`/`GoToR`), expand/collapse `/Count` state, `mark_dirty` bug (#15).

### `FR-20`: Links & Destinations — **Partial**
- Link dict writer has 7 action variants (`GoToPage` writes integer instead of page ref per ISO 32000-1); named destinations support 8 views (ignores `/Kids` & indirect refs, writes legacy PDF 1.1 `/Dests`).
- **Missing/Stubs:** GUI `OpenFile`/`SubmitForm`/`ResetForm` clicks are stubs; no link border styles; URL auto-detection regex doesn't create links; XFDF drops `/A`.

### `FR-21`: Accessibility (PDF/UA & WCAG 2.1) — **Partial / Stub**
- 7 automated presence checks + 3 hardcoded `NeedsManualCheck`; `/Info /Title`, `/DisplayDocTitle`, `/Lang`, `/Tabs /S` fixes work.
- **Stub/Missing:** `fix_ensure_tagged_pdf` creates an **empty `/StructTreeRoot` (`K: []`)** with only 8 RoleMap entries (`accessibility.rs:433-478`); **no tag tree editor (16 of 24 tags missing), no Reading Order tool, no alt-text setter, no per-element `/Lang`, no table headers/scope/summary editor, no Artifact marker**.

### `FR-22`: Standards Compliance (PDF/A, PDF/X, PDF/E) — **Partial / Stub**
- Covers 7 of 13 formats (`1b/2b/3b`, `X-1a/3/4`, `E-1`). **Missing `PDF/A-1a, 2a, 2u, 3a, 4`, `PDF/X-5`, and combined `PDF/A + PDF/UA`**.
- Validator never parses XMP or checks fonts/colors/transparency/TrimBox/BleedBox/Trapped/`/AF`.
- Font "embed" fixup inserts non-embedded Type 1 Helvetica dict (`standards.rs:244-275`); transparency flattening never invoked; **encryption removal corrupts files (P0 #8)**; XMP timestamp hardcoded to `"2026-10-24T12:00:00Z"`.

### `FR-23`: Print Production & Preflight — **Partial / Stub**
- **Preflight:** Only 3 hardcoded profiles (rejects PDF 2.0 at `preflight.rs:97`); **misses non-embedded fonts, image DPI, color spaces, transparency, TAC, overprint**; `ConvertRgbToCmyk` fixup is a **no-op** (`preflight.rs:414-416`); `SetPdfAOutputIntent` omits ICC stream; no custom profile CRUD/import/export.
- **Output Preview:** CMYK toggles + TAC highlight work (from RGB approximation); **Spot plates missing**; `simulate_paper_white` unused; **no overprint simulation**; **Object Inspector ignores `point`** (and GUI passes `[0.0, 0.0]`, `main.rs:13548`).
- **Prepress:** Printer marks implemented (minor bezier typo in bullseye); Ink Manager ignores target CMYK values and skips `DeviceN`/content streams; transparency flattener ignores `raster_vector_balance` and just zeroes `ca`/`CA`/`BM` + deletes `/Group`; trap presets are metadata-only.

### `FR-24`: Color Management — **Stub / Partial**
- **Zero `.icc`/`.icm` files exist in the repo (`FR-24.7`).**
- `generate_icc_bytes()` (`color_management.rs:117-246`) builds a **synthetic 3-tag header** (`desc`/`cprt`/`wtpt`) with no TRC, matrices, or LUTs.
- No ICC CMM library (`lcms2`/`qcms`/`moxcms`); transforms are naive algebraic UCR/GCR math; `AbsoluteColorimetric` == `RelativeColorimetric`; `convert_document_colors` only matches standalone `rg`/`RG`/`k`/`K` lines (misses images/shadings/XObjects/ICCBased/Gray).

### `FR-25`: PDF Optimization & Compression — **Partial / Stub**
- `optimize_document` only Flate-compresses streams and GCs unreachable objects (`optimize.rs:133-191`).
- **Missing:** Images panel (downsampling + 6 codecs), Fonts panel (subset/unembed), Transparency panel, Discard Objects (all 7 items), Discard User Data (all 6 items), invalid bookmarks/links & duplicate resource cleanup, target PDF 1.3–2.0 version, **ObjStm/XRef-stream writing**. `linearize_document` is broken (P0 #12).

### `FR-26`: Measurement & Geospatial — **Core Implemented (with gaps)**
- Real math for Distance, Perimeter, Area, all 8 linear (+9 area) units, scale/calibration, endpoint/midpoint/intersection snap, Haversine & spherical-excess geo math.
- **Gaps:** `/GCS` stored as string (no `/GEOGCS`/`/PROJCS`/WKT/EPSG/projected CRS); no perimeter/area annotation writer; GUI lacks Perimeter-only tool, snapping UI, and live cursor lat/lon readout.

### `FR-27`: Multimedia & Rich Media — **Stub**
- Dictionary writer/extractor only (`rich_media.rs`). **No H.264/MP4/MOV/AAC/MP3 codec validation, decoding, playback controls, or streaming**; poster image hardcodes 320×240 raw RGB (`rich_media.rs:182-194`); no floating window option.

### `FR-28`: 3D Content — **Stub**
- Dictionary writer/extractor only (`threed.rs`). **No U3D/PRC parser, 3D viewport/renderer, or interactive navigation**; `C2W` writes 9 floats instead of 12; `model_tree` field never written/read; render modes/lighting/cross-section are metadata dicts only.

### `FR-29`: File Attachments & Portfolios — **Core Implemented (with gaps)**
- Attachments & Portfolios CRUD/search/sort work.
- **Missing:** Attachment `ModDate`, **paperclip `/FileAttachment` annotations (`FR-29.1.4`)**, **PDF/A-3 `/AF` (`FR-29.1.5`)**, name-tree sorting/`/Kids` traversal, portfolio themes/custom headers/MIME filter, GUI portfolio viewer/extractor, cover page missing `/Resources /Font /F1`.

### `FR-30`: Batch Processing & Action Wizard — **Partial**
- 9 of 12 ops wired in `batch.rs` (**Convert to PDF & Export PDF missing**, Preflight discards report, **`Linearize` is a no-op** P0 #12, Bates resets `start_number` per file, JS errors swallowed, `SanitizeMetadata` skips XMP).
- `Prepare for Archiving` template doesn't convert to PDF/A or run OCR; no folder walker; GUI only exposes 6 ops synchronously with **no progress bar, cancel button, folder picker, or JSON import/export**.

### `FR-31`: Collaboration & Review — **Stub / Missing**
- Only basic CSV export (`Status` hardcoded `"Unspecified"`) and lossy annotation merge (`comments.rs:91-160`).
- **Missing:** Email-based review workflow (`EI-04.2`), reviewer view/comment tracking, PDF summary report, annotation permission controls/ACLs, full comment diffing.

### `FR-32`: Scanning & Scan Cleanup — **Stub (Hardware Missing)**
- `list_scanner_devices()` returns a hardcoded 2-item mock list (`scan_cleanup.rs:136-161`). **Zero TWAIN/WIA/ImageCapture/SANE/ADF integration**.
- `auto_crop_page`, `detect_skew_angle`, `despeckle`, `whiten_background`, `binarize_otsu` exist, **but no moiré removal**, `detect_page_orientation` only checks aspect ratio (`width/height > 1.25`), `dpi`/`duplex`/`Grayscale`/`run_ocr` are ignored.

### `FR-33`: Document Metadata & Properties — **Partial**
- Standard 8 `/Info` keys work (clobbers unknown/custom keys, ignores supplied `mod_date`).
- **Missing:** **XMP reader/editor (`FR-33.2`)**, **custom metadata properties (`FR-33.3`)**, **font/image/size stats (`FR-33.4`)**, **initial view prefs (`FR-33.5`)**, **`/OpenAction` API (`FR-33.6`)**.

### `FR-34`: Search — **Partial**
- Basic case/regex search + snippet + Find/Replace exist (`search.rs`), but `whole_word` is hardcoded `false` (`search.rs:149`), snippet slicing panics on UTF-8 (P0 #13), spurious spaces on `TJ` numbers.
- **Missing:** **Multi-file folder search (`FR-34.3`)**, **search bookmarks/comments/forms (`FR-34.4`)**, **proximity search (`FR-34.5`)**, **full-text catalog index (`FR-34.6`)**, **on-canvas match highlighting & coordinates (`FR-34.1`/`34.8`)**.

### `FR-35`: Printing — **Partial (No OS Print)**
- **Zero OS print APIs (Win32 Print / CUPS / macOS Print, `FR-35.1` / `EI-02.5`).** Only generates basic DSC PostScript (`print.rs:443-720`).
- Booklet/Poster/N-up are math-only (never imposed onto output); `copies`/`collate`/`orientation`/`scaling`/`duplex`/`annotation_mode`/`print_forms` are unused data fields; **OCG layer printing missing**; print preview is text-count metrics (no visual preview).

### `FR-36`: Plugin / Extension Architecture — **Stub**
- In-memory Rust trait + registry with 1 hardcoded `SampleWatermarkPlugin` (`plugin.rs:401`).
- **Missing:** **Dynamic shared libraries `.dll`/`.so`/`.dylib` (no `libloading`)**, **WASM plugins (no `wasmtime`/`wasmer`)**, **real sandboxing**, custom annotation/form hooks, dependency graph resolution, external SDK docs/sample crates/templates.

### `FR-37`: CLI (`ravpdf`) — **Core Implemented (with mismatches & bugs)**
- 52 subcommands (all 21 SRS commands have entries, plus 31 extra), **but**:
  - `convert`: **no HTML handler** (renders raw HTML tags as plain text); `--title` ignored for non-Markdown.
  - `optimize`: missing `--quality low|medium|high`; corrupts `--json` stdout.
  - `ocr`: uses `--lang` instead of `--language`.
  - `encrypt`: **missing `--permissions <flags>`** (hardcodes `Permissions::all_permitted()`).
  - `sign`: **missing `--certificate <cert.p12>`** (always generates ephemeral self-signed ID).
  - `validate`: **missing `pdf-ua`**; unknown standards silently fall back to `PdfA1b` and exit `0` on failure!
  - `bates`: **silently ignores `inputs[1..]`** (`main.rs:1896`).
  - `preflight`: only 3 profiles, silent fallback to `PdfA1b`, exits `0` on failure.
  - `batch`: signature mismatch (`batch run <inputs> --sequence <json> --output <dir>`, no `--input <folder>`).
  - `FR-37.3`: 16 commands ignore `--json`; 5 commands corrupt JSON stdout (`Audit`, `Measure`, `Optimize`, `Js`, `Comments`).
  - `FR-37.4`: **No distinct error exit codes** (all `anyhow` / 14 `exit(1)` calls return `1`).
  - `FR-37.5`: **No stdin piping** (no `"-"` handling).
  - `FR-37.6`: **`--quiet`/`-q` missing**; zero `tracing::` calls in `cli/src/main.rs`.
  - **`cli_tests.rs` never invokes the `ravpdf` binary** — all 22 tests call library APIs directly.

---

## 4. Non-Functional, External Interface & Data Requirements

| Category / ID | Status | Key Gaps & Evidence |
| :--- | :---: | :--- |
| **`NFR-01.3`–`01.6` Perf / Threading / GPU** | **Missing** | Zero background threads (`thread::`/`tokio`/`rayon`/`mpsc` absent in GUI); synchronous CPU `tiny-skia` on UI thread; no `wgpu`/Vulkan/Metal/DX12; SinglePage smooth-zoom re-rasterizes every frame (`main.rs:6699-6740`). |
| **`NFR-01.8` / `DR-02.2` LRU Cache** | **Partial** | Fixed 32-page LRU only in GUI (`tab.rs:149`); thumbnails **unbounded** (`tab.rs:220`); zero caching in `core`/`render`. |
| **`NFR-02.1` Max page 14400×14400 pt** | **Partial** | Single flat RGBA pixmap (no tiling): ~829 MB at 100%, **~3.4 TB at 6400%** (`render/lib.rs:92`). |
| **`NFR-03.1`–`03.2` Auto-save / Recovery** | **Partial** | 5-min auto-save exists, unconfigurable, uses full rewrite, never cleans up temp files on save/close, restored tab uses temp path as file path (`main.rs:913-949,16750-16945`). |
| **`NFR-03.3` Malformed PDF recovery** | **Partial** | **No brute-force XRef rebuild**; no `%PDF-` scan in first 1024 bytes; `/Prev` parse errors silently swallowed (`parser.rs:432,616`). |
| **`NFR-03.5` / `DR-02.5`–`2.6` Incremental Save** | **Partial** | `save_to_file` defaults to full rewrite, **not** incremental; always emits classic ASCII xref (invalid for XRef-stream PDFs); no free (`f`) entries; writer hardcodes `%PDF-1.7\n` and constant `/ID` (`writer.rs:42,95`); no compaction/version downgrade. |
| **`NFR-03.6` Rotating log file** | **Missing** | Stdout/stderr `tracing_subscriber::fmt::init()` only (`gui/main.rs:17109`). |
| **`NFR-04.1` JS Sandbox** | **Partial** | Real Boa VM isolation, **but no timeouts, instruction/loop limits, recursion or memory caps**. |
| **`NFR-04.2` Parser/Input Safety** | **Partial** | Unbounded image `Vec::with_capacity` (`interpreter.rs:776`); **no decompression bomb limits** in `filter.rs`; **unbounded recursion** on nested objects, `/Pages`, and Form XObjects; unchecked `i64 as u32/u16/usize` casts; `asn1.rs` length overflow & empty-slice panic. |
| **`NFR-04.4` Memory Zeroization** | **Missing** | `zeroize` unused by workspace crates; `DigitalId` derives `Debug, Clone, Serialize` holding plaintext `private_key_der`; GUI holds plain `String` passwords. |
| **`NFR-04.5`–`04.6` Trust & Warnings** | **Missing** | No Trust Settings UI; GUI executes link URLs (`ctx.open_url`) and JS with zero confirmation warnings (`main.rs:7153,7190`). |
| **`NFR-04.7` Audited Crypto Libraries** | **Non-Compliant** | No `ring`/`rustls`/`OpenSSL`; uses RustCrypto + hand-rolled ASN.1/CMS/X.509/PKCS#12/PDF-AES. |
| **`NFR-05.1`–`05.10` Usability** | **Partial / Missing** | Missing: customizable shortcuts, persistent layouts (`persistence` off), Quick Tools, system-following theme, Recent Files w/ thumbnails on welcome screen, file associations, Help docs (only `"About"` text). Tab bar dark colors clash in light mode. Drag-drop breaks after 1st PDF (`main.rs:16970`). |
| **`NFR-06.1`, `06.4`, `06.5` Platform & Packaging** | **Partial / Missing** | `release.yml` omits **Windows ARM64**; no `dirs`/`directories` crate (no AppData/Library/XDG config); **zero MSI/EXE/DMG/PKG/DEB/RPM/AppImage/Flatpak configs** (only `.zip`/`.tar.gz`). `eframe` omits `x11`/`wayland`. |
| **`NFR-07.2`–`07.8` Quality & CI** | **Partial / Missing** | Rustdoc missing on ~46% of `ravpdf-core` `pub` items (no `missing_docs` lint); no coverage measurement (80% target); **zero `.pdf` test fixtures**; **`proptest` declared but 0 usages**; **zero `criterion` benchmarks**; `cargo fmt --check` has `continue-on-error: true` (`rust.yml:49`); duplicate SLSA workflows (`release.yml` + `slsa-generic.yml`). |
| **`NFR-08.1`–`08.5` App Accessibility** | **Missing** | `accesskit` disabled (`Cargo.toml:57`); zero accessible labels; no high-contrast mode; no UI font-size setting; poor keyboard nav. |
| **`NFR-09.1`–`09.5` i18n / l10n** | **Stub / Missing** | No Fluent/gettext; `GuiLanguage::tr` is an inline match called in only **4 lines** (Crash Recovery modal); no CJK UI font; **no RTL layout**; hardcoded UTC dates. |
| **`NFR-10.1`–`10.4` Compliance & Licensing** | **Missing** | No `deny.toml`/license audit, no CycloneDX/SPDX SBOM, no export-control notice. **`LICENSE`, `LICENSE-MIT`, `LICENSE-APACHE` are missing** from repo root (broken links in `README.md`). Zero Adobe proprietary deps (`NFR-10.4` clean). |
| **`EI-01.1`–`01.9` GUI Chrome** | **Partial** | Missing `Window` menu, customizable toolbar, status bar page/total & cursor coords, **all `ProgressBar` widgets**, undockable/floating panels. |
| **`EI-02.1`–`02.5` Hardware** | **Missing** | No TWAIN/ImageCapture/SANE, no PKCS#11, no stylus pressure, no swipe-to-scroll (only pinch `zoom_delta`), no OS print APIs. |
| **`EI-03.1`–`03.5` Software** | **Missing / Partial** | No file associations, no IPC, clipboard is copy-text only (no cut/paste/images), no RFC 3161, no OCSP/CRL. |
| **`EI-04.1`–`04.4` Comms** | **Missing** | Zero HTTP/HTTPS/TLS 1.2+/SMTP/`mailto:`/proxy crates or code in workspace. |
| **`DR-01` Stream Filters (10 total)** | **Partial** | `ASCIIHex`/`ASCII85`/`RunLength` OK; `Flate`/`LZW` lack PNG/TIFF predictors & bomb limits (`LZW` hardcodes `early_change=true`); `CCITT` lacks G3-2D/error check/flags/encode; `JBIG2` hardcodes `globals=None` (no encode); `DCT` forces RGB8 (no encode); **`JPXDecode` & `Crypt` Missing**. |
| **`DR-02.1` Memory-mapped I/O** | **Missing** | `fs::read` + `.to_vec()` clone (~2× file size in RAM immediately, `document.rs:179,172`). |
| **`DR-02.4` App Data Dir** | **Missing** | No prefs, recent files, or custom stamps persistence. |
| **`DR-03.2`, `03.4`, `03.6` Fonts** | **Missing** | No font subsetting, no real system font enumeration, no substitution warnings on render. |

---

## 5. `README.md` vs Actual Codebase Mismatches

Multiple CLI examples and claims in [`README.md`](file:///c:/Users/nmmsr/Documents/SLIIT/Projects/rav_pdf/README.md) do not match the code:
- `split --pages --output-dir` → `--pages` requires a range; flag is `-o/--output`.
- `split --size-mb 5 --output-dir` → actual flags are `--max-size <bytes> -o <dir>`.
- `split --bookmarks --output-dir` → actual flags are `--by-bookmarks -o <dir>`.
- `encrypt --user-password --no-print --no-modify` → actual flag is `--password`; permission flags don't exist.
- `sign --cert id.p12 --password` → neither flag exists.
- `form autodetect` → `form auto-detect`; `form flatten` → top-level `flatten`.
- `watermark --rotation` → `--angle`; `bates --position` → doesn't exist.
- `standards validate/convert --standard` → actual flag is `--format`.
- `prepress marks --crop --bleed --slug` → actual flags `--trim`, `--slug-margin`.
- `optimize --compress-streams --remove-unreferenced` & `ravpdf linearize` → don't exist (only `optimize --linearize`).
- Claims WebP export & `PDF/A-4` support (neither exists).
- Dead links to `LICENSE`, `LICENSE-MIT`, `LICENSE-APACHE`.

---

## 6. Recommended Prioritized Implementation Roadmap

### Phase 1 — P0 Security, Integrity & Data-Loss Fixes
1. Fix `ravpdf-crypto`: enforce `rsa_sig_verified` in `cms.rs`; stop returning `Valid` on errors/`None`; implement real ISO 32000-1 R4 AES-128 & ISO 32000-2 R6 AES-256 (plus RC4 40/128 if needed), encrypt strings, verify passwords in `decrypt_document`, use `zeroize`, switch to real PKCS#12 parsing, and use `save_incremental()` for signing/co-signing.
2. Fix `redact.rs`: implement genuine content-stream operator excision + raster image pixel masking + full 9-item sanitize + `FR-15.7` pre-sign redaction gate.
3. Fix `ravpdf-edit`: preserve `/Resources`, `/Annots`, `/Rotate`, and all boxes in `merge`, `split`, `extract`, and remap indirect refs in `insert_pages_from_document` / `replace_page`; fix `replace_text_span_in_page` double-escape/`TJ` corruption; fix `outline.rs` `mark_dirty`.
4. Fix `ravpdf-forms`: fix `flatten_form` escaping/`/F1`/dangling refs, write `CheckboxStyle`, add parent `/Kids` for radio groups, parse `/DA`/`/MK` in `from_dictionary`.
5. Fix `standards.rs` (don't strip `/Encrypt` without decrypting), `batch.rs` (stop discarding `linearize`), GUI bugs (Save/Ctrl+S error handling, UTF-8 tab slicing, `target_zoom`, `tab.rotation`, `toggle_layer_visibility`, `eframe` `x11`/`wayland`/`accesskit`), and add root `LICENSE-MIT`/`LICENSE-APACHE`.

### Phase 2 — Core PDF Engine Fidelity & Performance
1. `ravpdf-core`: PDF 1.0–2.0 header/version writing, `ObjStm` + XRef-stream writing, brute-force XRef recovery, real linearization, PNG/TIFF predictors, `LZW EarlyChange` & `JBIG2Globals` wiring, `JPXDecode`, `Crypt` filter, decompression bomb & recursion limits, `memmap2` I/O, incremental save as default.
2. `ravpdf-render`: Wire `cs`/`CS` + `ICCBased`/`Indexed`/`DeviceN`/`Pattern`, real Type 1–7 shadings & patterns, inline images, `d` dash operator, `/SMask` & transparency groups, Form XObject bbox/isolation/resource scoping, 14 std fonts + Type 1/Type 3/CID CMap + `rustybuzz`/`harfbuzz` shaping + system font enum + font subsetting, visible signature `/AP` rendering.
3. Performance: background render threads, `wgpu` backend (or opt-in feature), configurable LRU cache for pages & thumbnails, tiled rendering for large pages/high zoom.

### Phase 3 — Major Functional Gaps (Acrobat Parity)
1. **Forms/JS/Annotations:** Real barcodes (QR/Code128/PDF417), validation/calc/format builders, XFA decision (implement or scope out), fix Boa JS (`this` binding, `color`/`util`/`global`, `/AA` events, loop/memory limits), Caret/ReplaceText, threaded replies/status/filter/sort, FDF, custom image/PDF stamps.
2. **Conversion & Editing:** HTML/CSS-to-PDF engine, fix OOXML `Event::Empty`/`inlineStr` + real styled export, TIFF/BMP/WebP export, undo/redo stack, spell check, full Find/Replace + on-canvas highlight + multi-file/catalog search, true visual/pixel document comparison.
3. **Standards, Print Production & Accessibility:** Real ICC profiles & CMM (`lcms2`/`moxcms`), real preflight checks/fixups & Output Preview Object Inspector/Spot plates, full PDF/UA tag tree editor + reading order + alt text, PDF/A-1a/2a/2u/3a/4 & PDF/X-5, OS print spooling + real imposition.
4. **CLI & GUI Polish:** Fix all FR-37 flag/exit-code/stdin/`--quiet`/`--json` gaps, add binary-level CLI tests, drag-drop reorder/tabs, progress bars + async jobs, Recent Files/prefs persistence, Trust Settings/security warnings.

### Phase 4 — Enterprise, Hardware, Network & Compliance
1. PAdES/CAdES, RFC 3161 TSA, OCSP/CRL, TLS 1.2+/HTTPS/proxy, trust store, PKCS#11.
2. TWAIN/ImageCapture/SANE scanning, virtual Print-to-PDF driver, email review/SMTP.
3. Dynamic `.dll`/`.so`/`.dylib` (`libloading`) & WASM (`wasmtime`) plugins with sandboxing.
4. Multimedia playback & 3D U3D/PRC viewport.
5. `proptest` suites, `criterion` benches, reference PDF fixtures, rustdoc enforcement, `cargo fmt` CI gate, Windows ARM64 + native installers, `deny.toml`, SBOM, crypto export-control notice, Fluent i18n + RTL + AccessKit.
