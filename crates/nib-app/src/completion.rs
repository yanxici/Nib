use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use nib_core::BufferSnapshot;

const MAX_WORDS: usize = 5000;
const MAX_WORD_CHARS: usize = 64;

enum Request {
    Build {
        generation: u64,
        revision: u64,
        snapshot: BufferSnapshot,
    },
}

pub struct WordIndex {
    pub revision: u64,
    pub words: Vec<String>,
}

pub struct CompletionEvent {
    pub generation: u64,
    pub index: WordIndex,
}

pub struct CompletionService {
    tx: Sender<Request>,
    rx: Receiver<CompletionEvent>,
    generation: Arc<AtomicU64>,
    _thread: JoinHandle<()>,
}

impl CompletionService {
    pub fn new() -> Self {
        let (tx, requests) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = generation.clone();
        let thread = thread::Builder::new()
            .name("nib-word-index".to_string())
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    let Request::Build {
                        generation,
                        revision,
                        snapshot,
                    } = request;
                    if worker_generation.load(Ordering::Relaxed) != generation {
                        continue;
                    }
                    let words = collect_words(&snapshot, &worker_generation, generation);
                    if worker_generation.load(Ordering::Relaxed) != generation {
                        continue;
                    }
                    if events
                        .send(CompletionEvent {
                            generation,
                            index: WordIndex { revision, words },
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("spawn nib-word-index");
        Self {
            tx,
            rx,
            generation,
            _thread: thread,
        }
    }

    pub fn request(&self, generation: u64, revision: u64, snapshot: BufferSnapshot) -> bool {
        self.generation.store(generation, Ordering::Relaxed);
        self.tx
            .send(Request::Build {
                generation,
                revision,
                snapshot,
            })
            .is_ok()
    }

    pub fn try_recv(&self) -> Option<CompletionEvent> {
        self.rx.try_recv().ok()
    }
}

fn collect_words(snapshot: &BufferSnapshot, generation: &AtomicU64, expected: u64) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for line in 0..snapshot.len_lines() {
        if line % 512 == 0 && generation.load(Ordering::Relaxed) != expected {
            return Vec::new();
        }
        let text = snapshot.line_text(line).unwrap_or_default();
        for character in text.chars() {
            if character.is_alphanumeric() || character == '_' {
                if current.chars().count() < MAX_WORD_CHARS {
                    current.push(character);
                }
            } else {
                push_word(&mut words, &mut current);
                if words.len() >= MAX_WORDS {
                    return words;
                }
            }
        }
        push_word(&mut words, &mut current);
        if words.len() >= MAX_WORDS {
            return words;
        }
    }
    words
}

fn push_word(words: &mut Vec<String>, current: &mut String) {
    if current.chars().count() >= 3 && !words.iter().any(|word| word == current) {
        words.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nib_core::Buffer;

    #[test]
    fn collects_unique_document_words() {
        let mut buffer = Buffer::new();
        buffer
            .replace_range(0..0, "alpha beta alpha gamma_x 中文")
            .unwrap();
        let snapshot = buffer.snapshot();
        let generation = AtomicU64::new(1);
        let words = collect_words(&snapshot, &generation, 1);
        assert!(words.contains(&"alpha".to_string()));
        assert!(words.contains(&"beta".to_string()));
        assert!(words.contains(&"gamma_x".to_string()));
        assert_eq!(words.iter().filter(|word| *word == "alpha").count(), 1);
    }
}
