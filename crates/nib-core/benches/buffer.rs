use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use nib_core::{Buffer, Position};

fn synthetic_lines(count: usize) -> String {
    let mut text = String::with_capacity(count * 48);
    for line in 0..count {
        text.push_str(&format!("let value_{line} = compute({line});\n"));
    }
    text
}

fn bench_line_lookup(c: &mut Criterion) {
    let buffer = Buffer::from_text(&synthetic_lines(100_000));
    c.bench_function("line_text at 50k", |b| {
        b.iter(|| black_box(buffer.line_text(50_000).unwrap()))
    });
    c.bench_function("position_to_char at 50k", |b| {
        b.iter(|| black_box(buffer.position_to_char(Position::new(50_000, 10)).unwrap()))
    });
}

criterion_group!(benches, bench_line_lookup);
criterion_main!(benches);
