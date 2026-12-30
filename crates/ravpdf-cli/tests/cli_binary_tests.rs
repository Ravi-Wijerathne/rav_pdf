//! Binary-level integration tests invoking the compiled `ravpdf` CLI executable (FR-37.*).

use ravpdf_core::document::PdfDocument;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn ravpdf_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ravpdf")
}

fn make_temp_dir(label: &str) -> PathBuf {
    let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ravpdf_bin_test_{}_{}_{}",
        label,
        std::process::id(),
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn create_sample_pdf(path: &Path, pages: usize) {
    let mut doc = PdfDocument::new();
    for i in 0..pages {
        let content = format!("BT /F1 12 Tf 72 720 Td (Sample Page {}) Tj ET", i + 1);
        doc.add_page_with_content(612.0, 792.0, content.into_bytes());
    }
    doc.save_to_file(path).expect("save sample pdf");
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(ravpdf_bin())
        .args(args)
        .output()
        .expect("execute ravpdf binary")
}

#[test]
fn test_cli_info_json_and_quiet() {
    let dir = make_temp_dir("info_json");
    let pdf = dir.join("sample.pdf");
    create_sample_pdf(&pdf, 3);

    let out = run_cli(&["--json", "info", pdf.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("info --json must emit valid JSON");
    assert_eq!(parsed["page_count"], 3);

    let opt_out = dir.join("opt.pdf");
    let opt = run_cli(&[
        "--json",
        "optimize",
        pdf.to_str().unwrap(),
        "-o",
        opt_out.to_str().unwrap(),
    ]);
    assert!(
        opt.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&opt.stderr)
    );
    let opt_json: serde_json::Value =
        serde_json::from_slice(&opt.stdout).expect("optimize --json must emit clean JSON");
    assert!(opt_json.is_object());

    let quiet_out = dir.join("opt_q.pdf");
    let quiet = run_cli(&[
        "--quiet",
        "optimize",
        pdf.to_str().unwrap(),
        "-o",
        quiet_out.to_str().unwrap(),
    ]);
    assert!(quiet.status.success());
    assert!(
        quiet.stdout.is_empty(),
        "--quiet must suppress informational stdout"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cli_encrypt_permissions_and_decrypt_validation() {
    let dir = make_temp_dir("encrypt");
    let input = dir.join("plain.pdf");
    let encrypted = dir.join("enc.pdf");
    let decrypted = dir.join("dec.pdf");
    create_sample_pdf(&input, 1);

    let enc = run_cli(&[
        "encrypt",
        input.to_str().unwrap(),
        "-o",
        encrypted.to_str().unwrap(),
        "--password",
        "userSecret",
        "--owner-password",
        "ownerSecret",
        "--permissions",
        "print,copy",
    ]);
    assert!(
        enc.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&enc.stderr)
    );

    // Wrong password must fail with non-zero exit code
    let bad_dec = run_cli(&[
        "decrypt",
        encrypted.to_str().unwrap(),
        "-o",
        decrypted.to_str().unwrap(),
        "--password",
        "wrongPass",
    ]);
    assert!(!bad_dec.status.success());

    // Right password succeeds
    let good_dec = run_cli(&[
        "decrypt",
        encrypted.to_str().unwrap(),
        "-o",
        decrypted.to_str().unwrap(),
        "--password",
        "ownerSecret",
    ]);
    assert!(
        good_dec.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&good_dec.stderr)
    );
    assert!(decrypted.exists());

    // Unknown permission token fails
    let bad_perm = run_cli(&[
        "encrypt",
        input.to_str().unwrap(),
        "-o",
        encrypted.to_str().unwrap(),
        "--password",
        "pw",
        "--permissions",
        "bogus-perm",
    ]);
    assert!(!bad_perm.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cli_validation_errors_and_bates_multi_file() {
    let dir = make_temp_dir("errors_bates");
    let pdf1 = dir.join("doc1.pdf");
    let pdf2 = dir.join("doc2.pdf");
    create_sample_pdf(&pdf1, 2);
    create_sample_pdf(&pdf2, 1);

    // Unknown standard must fail (no silent PdfA1b fallback)
    let bad_std = run_cli(&[
        "validate",
        pdf1.to_str().unwrap(),
        "--standard",
        "not-a-real-standard",
    ]);
    assert!(!bad_std.status.success());

    // Unknown preflight profile must fail
    let bad_pf = run_cli(&[
        "preflight",
        pdf1.to_str().unwrap(),
        "--profile",
        "unknown-profile",
    ]);
    assert!(!bad_pf.status.success());

    // HTML conversion now parses markup cleanly via scraper and writes a valid PDF (FR-03.1.5)
    let html_in = dir.join("index.html");
    std::fs::write(&html_in, "<h1>Hello</h1>").expect("write html");
    let html_out = dir.join("html.pdf");
    let html_res = run_cli(&[
        "convert",
        html_in.to_str().unwrap(),
        "-o",
        html_out.to_str().unwrap(),
    ]);
    assert!(
        html_res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&html_res.stderr)
    );
    assert!(PdfDocument::load_from_file(&html_out).unwrap().page_count() >= 1);

    // Compare unsupported output extension must fail
    let cmp_bad = run_cli(&[
        "compare",
        pdf1.to_str().unwrap(),
        pdf2.to_str().unwrap(),
        "-o",
        dir.join("report.txt").to_str().unwrap(),
    ]);
    assert!(!cmp_bad.status.success());

    // Malformed split --pages must fail
    let split_bad = run_cli(&[
        "split",
        pdf1.to_str().unwrap(),
        "--pages",
        "1-abc",
        "-o",
        dir.join("split_out").to_str().unwrap(),
    ]);
    assert!(!split_bad.status.success());

    // Audit --auto-fix without --output must fail
    let audit_bad = run_cli(&["audit", pdf1.to_str().unwrap(), "--auto-fix"]);
    assert!(!audit_bad.status.success());

    // Multi-file continuous Bates numbering outputs both files with sequential numbers
    let bates_dir = dir.join("bates_out");
    let bates_res = run_cli(&[
        "bates",
        pdf1.to_str().unwrap(),
        pdf2.to_str().unwrap(),
        "--prefix",
        "EX-",
        "--start",
        "1",
        "--digits",
        "4",
        "-o",
        bates_dir.to_str().unwrap(),
    ]);
    assert!(
        bates_res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&bates_res.stderr)
    );
    let out1 = PdfDocument::load_from_file(bates_dir.join("doc1.pdf")).expect("load bates 1");
    let out2 = PdfDocument::load_from_file(bates_dir.join("doc2.pdf")).expect("load bates 2");
    let c1 = String::from_utf8_lossy(&out1.get_page_content(1).unwrap()).into_owned();
    let c2 = String::from_utf8_lossy(&out2.get_page_content(0).unwrap()).into_owned();
    assert!(
        c1.contains("EX-0002"),
        "expected EX-0002 on doc1 page 2: {}",
        c1
    );
    assert!(
        c2.contains("EX-0003"),
        "expected EX-0003 on doc2 page 1: {}",
        c2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cli_objstm_standards_pdfua_watermark_and_search_index() {
    let dir = make_temp_dir("new_cli_flags");
    let pdf = dir.join("sample.pdf");
    create_sample_pdf(&pdf, 2);

    // 1. Optimize with --objstm and --target-version 1.7
    let objstm_out = dir.join("objstm.pdf");
    let opt = run_cli(&[
        "--json",
        "optimize",
        pdf.to_str().unwrap(),
        "-o",
        objstm_out.to_str().unwrap(),
        "--objstm",
        "--target-version",
        "1.7",
    ]);
    assert!(
        opt.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&opt.stderr)
    );
    let raw = std::fs::read(&objstm_out).expect("read objstm");
    let raw_str = String::from_utf8_lossy(&raw);
    assert!(raw_str.contains("/ObjStm") && raw_str.contains("/XRef"));

    // 2. Standards PDF/A-2b + PDF/UA-1 convert & validate
    let dual_out = dir.join("dual.pdf");
    let conv = run_cli(&[
        "standards",
        "convert",
        pdf.to_str().unwrap(),
        "-o",
        dual_out.to_str().unwrap(),
        "--format",
        "pdfa-2b",
        "--with-pdfua",
    ]);
    assert!(
        conv.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&conv.stderr)
    );
    let val = run_cli(&[
        "standards",
        "validate",
        dual_out.to_str().unwrap(),
        "--format",
        "pdfa-2b",
        "--with-pdfua",
    ]);
    assert!(
        val.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&val.stderr)
    );

    // 3. Watermark behind + odd pages + print-only, then --remove
    let wm_out = dir.join("wm.pdf");
    let wm = run_cli(&[
        "watermark",
        pdf.to_str().unwrap(),
        "-o",
        wm_out.to_str().unwrap(),
        "--text",
        "PRINT-CONF",
        "--layer",
        "behind",
        "--pages",
        "odd",
        "--print-only",
    ]);
    assert!(
        wm.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&wm.stderr)
    );
    let wm_doc = PdfDocument::load_from_file(&wm_out).expect("load wm");
    assert!(String::from_utf8_lossy(&wm_doc.get_page_content(0).unwrap()).contains("PRINT-CONF"));
    assert!(!String::from_utf8_lossy(&wm_doc.get_page_content(1).unwrap()).contains("PRINT-CONF"));

    let wm_rm = dir.join("wm_removed.pdf");
    let rm = run_cli(&[
        "watermark",
        wm_out.to_str().unwrap(),
        "-o",
        wm_rm.to_str().unwrap(),
        "--remove",
    ]);
    assert!(
        rm.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rm.stderr)
    );
    let rm_doc = PdfDocument::load_from_file(&wm_rm).expect("load wm removed");
    assert!(!String::from_utf8_lossy(&rm_doc.get_page_content(0).unwrap()).contains("PRINT-CONF"));

    // 4. Folder full-text index build + query
    let idx_path = dir.join("index.json");
    let build = run_cli(&[
        "search",
        dir.to_str().unwrap(),
        "--build-index",
        idx_path.to_str().unwrap(),
    ]);
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let query = run_cli(&[
        "--json",
        "search",
        dir.to_str().unwrap(),
        "--use-index",
        idx_path.to_str().unwrap(),
        "--query",
        "Sample Page",
    ]);
    assert!(
        query.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&query.stderr)
    );
    let hits: serde_json::Value = serde_json::from_slice(&query.stdout).expect("valid index JSON");
    assert!(!hits.as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cli_pass13_to_15_commands_end_to_end() {
    let dir = make_temp_dir("pass13_15");
    let pdf = dir.join("sample.pdf");
    create_sample_pdf(&pdf, 2);

    // 1. convert SVG -> PDF
    let svg_in = dir.join("art.svg");
    let svg_pdf = dir.join("art.pdf");
    std::fs::write(
        &svg_in,
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60" viewBox="0 0 80 60"><rect width="80" height="60" fill="red"/></svg>"#,
    )
    .expect("write svg");
    let out = run_cli(&[
        "convert",
        svg_in.to_str().unwrap(),
        "-o",
        svg_pdf.to_str().unwrap(),
        "--dpi",
        "72",
    ]);
    assert!(
        out.status.success(),
        "convert svg stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        PdfDocument::load_from_file(&svg_pdf).unwrap().page_count(),
        1
    );

    // 2. convert HTML -> PDF
    let html_in = dir.join("page.html");
    let html_pdf = dir.join("page.pdf");
    std::fs::write(
        &html_in,
        "<!doctype html><html><head><title>WebDoc</title></head><body><p>See <a href=\"https://example.org\">link</a></p></body></html>",
    )
    .expect("write html");
    let out = run_cli(&[
        "convert",
        html_in.to_str().unwrap(),
        "-o",
        html_pdf.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "convert html stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(PdfDocument::load_from_file(&html_pdf).unwrap().page_count() >= 2);

    // 3. render-batch parallel PNGs
    let render_dir = dir.join("rendered");
    let out = run_cli(&[
        "--json",
        "render-batch",
        pdf.to_str().unwrap(),
        "-o",
        render_dir.to_str().unwrap(),
        "--dpi",
        "72",
    ]);
    assert!(
        out.status.success(),
        "render stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(render_dir.join("page_1.png").exists());
    assert!(render_dir.join("page_2.png").exists());

    // 4. sign --export-p12 then re-sign using --p12
    let p12 = dir.join("id.p12");
    let signed1 = dir.join("signed1.pdf");
    let signed2 = dir.join("signed2.pdf");
    let out = run_cli(&[
        "sign",
        pdf.to_str().unwrap(),
        "-o",
        signed1.to_str().unwrap(),
        "--signer",
        "CLI Test Signer",
        "--export-p12",
        p12.to_str().unwrap(),
        "--p12-password",
        "pw123",
    ]);
    assert!(
        out.status.success(),
        "sign export p12 stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(p12.exists());
    let out = run_cli(&[
        "--json",
        "sign",
        pdf.to_str().unwrap(),
        "-o",
        signed2.to_str().unwrap(),
        "--p12",
        p12.to_str().unwrap(),
        "--p12-password",
        "pw123",
    ]);
    assert!(
        out.status.success(),
        "sign import p12 stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let sign_json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("sign json");
    assert_eq!(sign_json["signer"], "CLI Test Signer");
    assert_eq!(sign_json["p12_imported"], true);

    // 5. plugins --wasm (wasmi sandbox)
    let wasm_path = dir.join("add.wasm");
    const WASM_ADD: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f,
        0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x07, 0x01, 0x03, b'a', b'd', b'd', 0x00, 0x00,
        0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a, 0x0b,
    ];
    std::fs::write(&wasm_path, WASM_ADD).expect("write wasm");
    let out = run_cli(&[
        "--json",
        "plugins",
        "--wasm",
        wasm_path.to_str().unwrap(),
        "--export",
        "add",
        "--args",
        "19,23",
    ]);
    assert!(
        out.status.success(),
        "plugins wasm stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wasm_json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("wasm json");
    assert_eq!(wasm_json["result"], 42);

    // 6. ltv timestamp-req
    let tsq = dir.join("req.tsq");
    let out = run_cli(&[
        "ltv",
        "timestamp-req",
        "-i",
        pdf.to_str().unwrap(),
        "-o",
        tsq.to_str().unwrap(),
        "--nonce",
        "77",
    ]);
    assert!(
        out.status.success(),
        "ltv tsq stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tsq.exists() && std::fs::metadata(&tsq).unwrap().len() > 20);

    // 7. review-email --output-eml
    let eml = dir.join("review.eml");
    let out = run_cli(&[
        "review-email",
        "--from",
        "a@example.org",
        "--to",
        "b@example.org",
        "--subject",
        "Draft Check",
        "--attach",
        pdf.to_str().unwrap(),
        "--output-eml",
        eml.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "review-email stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let eml_text = std::fs::read_to_string(&eml).expect("read eml");
    assert!(eml_text.contains("Draft Check") && eml_text.contains("application/pdf"));

    // 8. rc4-legacy round-trip
    let rc4_in = dir.join("plain.bin");
    let rc4_enc = dir.join("enc.bin");
    let rc4_dec = dir.join("dec.bin");
    std::fs::write(&rc4_in, b"legacy-stream-data").expect("write rc4 in");
    assert!(run_cli(&[
        "rc4-legacy",
        "--key-hex",
        "0123456789",
        "-i",
        rc4_in.to_str().unwrap(),
        "-o",
        rc4_enc.to_str().unwrap(),
    ])
    .status
    .success());
    assert!(run_cli(&[
        "rc4-legacy",
        "--key-hex",
        "0123456789",
        "-i",
        rc4_enc.to_str().unwrap(),
        "-o",
        rc4_dec.to_str().unwrap(),
    ])
    .status
    .success());
    assert_eq!(std::fs::read(&rc4_dec).unwrap(), b"legacy-stream-data");

    let _ = std::fs::remove_dir_all(&dir);
}
