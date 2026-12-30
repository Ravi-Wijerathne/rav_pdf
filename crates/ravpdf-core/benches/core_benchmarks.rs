//! Performance benchmarks for core RavPDF subsystems (NFR-07.6).

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use ravpdf_core::document::PdfDocument;
use ravpdf_core::filter::{
    decode_ascii85, decode_flate, decode_lzw, encode_ascii85, encode_flate, encode_lzw,
};
use ravpdf_core::lexer::{Lexer, Token};
use ravpdf_core::writer::PdfWriter;

fn bench_stream_filters(c: &mut Criterion) {
    let payload: Vec<u8> = (0..16 * 1024)
        .map(|i| ((i * 31 + 17) % 256) as u8)
        .collect();

    let flate_enc = encode_flate(&payload).expect("encode flate");
    let lzw_enc = encode_lzw(&payload, true).expect("encode lzw");
    let a85_enc = encode_ascii85(&payload).expect("encode ascii85");

    let mut group = c.benchmark_group("stream_filters");
    group.bench_function("flate_encode_16k", |b| {
        b.iter(|| encode_flate(black_box(&payload)).expect("flate encode"))
    });
    group.bench_function("flate_decode_16k", |b| {
        b.iter(|| decode_flate(black_box(&flate_enc)).expect("flate decode"))
    });
    group.bench_function("lzw_encode_16k", |b| {
        b.iter(|| encode_lzw(black_box(&payload), true).expect("lzw encode"))
    });
    group.bench_function("lzw_decode_16k", |b| {
        b.iter(|| decode_lzw(black_box(&lzw_enc), true).expect("lzw decode"))
    });
    group.bench_function("ascii85_encode_16k", |b| {
        b.iter(|| encode_ascii85(black_box(&payload)).expect("ascii85 encode"))
    });
    group.bench_function("ascii85_decode_16k", |b| {
        b.iter(|| decode_ascii85(black_box(&a85_enc)).expect("ascii85 decode"))
    });
    group.finish();
}

fn bench_lexer_and_roundtrip(c: &mut Criterion) {
    let mut doc = PdfDocument::new();
    for i in 0..20 {
        let content = format!(
            "BT /F1 12 Tf 72 720 Td (Benchmark page {} with sample text) Tj ET\n",
            i + 1
        );
        doc.add_page_with_content(612.0, 792.0, content.into_bytes());
    }
    let pdf_bytes =
        PdfWriter::write_document(&doc.objects, doc.root_id, doc.info_id).expect("write pdf");

    c.bench_function("lexer_scan_20_page_pdf", |b| {
        b.iter(|| {
            let mut lexer = Lexer::new(black_box(&pdf_bytes));
            let mut count = 0usize;
            while let Ok(tok) = lexer.next_token() {
                if matches!(tok, Token::Eof) {
                    break;
                }
                count += 1;
            }
            count
        })
    });

    c.bench_function("document_write_20_pages", |b| {
        b.iter(|| {
            let d = black_box(&doc);
            PdfWriter::write_document(&d.objects, d.root_id, d.info_id).expect("write pdf")
        })
    });

    c.bench_function("document_load_20_pages", |b| {
        b.iter(|| PdfDocument::load_from_bytes(black_box(&pdf_bytes)).expect("load pdf"))
    });
}

criterion_group!(benches, bench_stream_filters, bench_lexer_and_roundtrip);
criterion_main!(benches);
