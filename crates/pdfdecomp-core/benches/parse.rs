use criterion::{criterion_group, criterion_main, Criterion};

fn bench_parse(c: &mut Criterion) {
    let path = std::path::Path::new("../../tests/fixtures/paper_50_pages.pdf");
    if !path.exists() {
        return;
    }
    let bytes = std::fs::read(path).unwrap();
    c.bench_function("parse_50_page_paper", |b| {
        b.iter(|| pdfdecomp_core::open_document(&bytes).unwrap())
    });
}

criterion_group!(benches, bench_parse);
criterion_main!(benches);
