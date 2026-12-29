/// Zero-based logical text position.
///
/// `column` counts Unicode scalar values, not bytes and not display cells.
/// The editor's byte/UTF-8 conversion belongs at the UI/GPUI boundary.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}
