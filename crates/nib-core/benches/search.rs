use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use nib_core::search::{find_all, replace_all, SearchOptions};

fn synthetic_source(lines: usize) -> String {
    let mut text = String::with_capacity(lines * 64);
    for line in 0..lines {
        text.push_str(&format!(
            "fn handler_{line}(request: Request) -> Result<Response> {{ /* {line} */ }}\n"
        ));
    }
    text
}

fn bench_search(c: &mut Criterion) {
    let text = synthetic_source(120_000);
    let literal = SearchOptions::default();
    let regex = SearchOptions {
        regex: true,
        ..SearchOptions::default()
    };

    c.bench_function("find literal over 120k lines", |b| {
        b.iter(|| black_box(find_all(&text, "handler_999", literal, 10_000).unwrap()))
    });
    c.bench_function("find regex over 120k lines", |b| {
        b.iter(|| black_box(find_all(&text, r"handler_(\d+)\(request", regex, 10_000).unwrap()))
    });
    c.bench_function("replace regex capture over 120k lines", |b| {
        b.iter(|| black_box(replace_all(&text, r"handler_(\d+)\(", "handle_$1(", regex).unwrap()))
    });
}

criterion_group!(benches, bench_search);
criterion_main!(benches);
