use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use nib_ui::viewport::{SyntheticSource, Viewport};

fn bench_scroll(c: &mut Criterion) {
    let mut viewport = Viewport::new(Box::new(SyntheticSource::new(1_000_000)), 1_000_000, 64);
    c.bench_function("viewport scroll by one row (64 lines)", |b| {
        b.iter(|| {
            viewport.scroll_by(1);
            if viewport.top_line() > 999_000 {
                viewport.scroll_to_line(0);
            }
            black_box(viewport.top_line());
        })
    });
}

criterion_group!(benches, bench_scroll);
criterion_main!(benches);
