#![allow(dead_code, unused_imports)]

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use nib_core::Position;

#[path = "../src/atomic.rs"]
mod atomic;
#[path = "../src/document.rs"]
mod document;

use document::Document;

fn synthetic_document(lines: usize) -> Document {
    let mut text = String::with_capacity(lines * 48);
    for line in 0..lines {
        text.push_str(&format!("let value_{line} = compute({line});\n"));
    }
    let mut document = Document::from_text(&text);
    for line in (100..lines).step_by(lines / 20).take(20) {
        document.toggle_extra_cursor(Position::new(line, 10));
    }
    document
}

fn bench_multi_cursor(c: &mut Criterion) {
    let mut document = synthetic_document(100_000);
    c.bench_function("20-cursor insert and undo over 100k lines", |b| {
        b.iter(|| {
            black_box(document.insert_multi("x"));
            document.undo();
        })
    });
}

criterion_group!(benches, bench_multi_cursor);
criterion_main!(benches);
