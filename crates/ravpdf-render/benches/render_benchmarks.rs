//! Performance benchmarks for RavPDF rendering engine (NFR-07.6, NFR-01.2).

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use ravpdf_core::document::PdfDocument;
use ravpdf_render::{
    render_page, render_page_region, render_page_with_cache, RenderCache, RenderOptions,
    RenderRegion,
};

fn build_text_heavy_doc() -> PdfDocument {
    let mut doc = PdfDocument::new();
    let mut stream = String::from("BT\n /F1 11 Tf\n");
    for line in 0..45 {
        let y = 760 - line * 15;
        stream.push_str(&format!(
            "1 0 0 1 48 {y} Tm (The quick brown fox jumps over the lazy dog 0123456789.) Tj\n"
        ));
    }
    stream.push_str("ET\n");
    doc.add_page_with_content(612.0, 792.0, stream.into_bytes());
    doc
}

fn build_vector_heavy_doc() -> PdfDocument {
    let mut doc = PdfDocument::new();
    let mut stream = String::new();
    for i in 0..250 {
        let x = (i % 25) as f32 * 22.0 + 20.0;
        let y = (i / 25) as f32 * 70.0 + 20.0;
        stream.push_str(&format!(
            "q 0.2 0.4 0.8 rg {x} {y} 18 50 re f 0 0 0 RG 1 w {x} {y} 18 50 re S Q\n"
        ));
    }
    doc.add_page_with_content(612.0, 792.0, stream.into_bytes());
    doc
}

fn bench_render_engine(c: &mut Criterion) {
    let text_doc = build_text_heavy_doc();
    let vector_doc = build_vector_heavy_doc();
    let opts_1x = RenderOptions::default();
    let opts_8x = RenderOptions {
        zoom: 8.0,
        ..Default::default()
    };
    let region = RenderRegion {
        x: 512,
        y: 512,
        width: 512,
        height: 512,
    };

    let text_cache = RenderCache::new();
    let _ = render_page_with_cache(&text_doc, 0, &opts_1x, &text_cache);

    let vector_cache = RenderCache::new();
    let _ = render_page_with_cache(&vector_doc, 0, &opts_1x, &vector_cache);

    let mut group = c.benchmark_group("render_engine");
    group.bench_function("text_page_1x_uncached", |b| {
        b.iter(|| render_page(black_box(&text_doc), 0, black_box(&opts_1x)).unwrap())
    });
    group.bench_function("text_page_1x_cached", |b| {
        b.iter(|| {
            render_page_with_cache(
                black_box(&text_doc),
                0,
                black_box(&opts_1x),
                black_box(&text_cache),
            )
            .unwrap()
        })
    });
    group.bench_function("vector_page_1x_cached", |b| {
        b.iter(|| {
            render_page_with_cache(
                black_box(&vector_doc),
                0,
                black_box(&opts_1x),
                black_box(&vector_cache),
            )
            .unwrap()
        })
    });
    group.bench_function("text_tile_512_at_8x_cached", |b| {
        b.iter(|| {
            render_page_region(
                black_box(&text_doc),
                0,
                black_box(&opts_8x),
                Some(region),
                Some(black_box(&text_cache)),
            )
            .unwrap()
        })
    });
    group.finish();
}

criterion_group!(benches, bench_render_engine);
criterion_main!(benches);
