//! Background tree-sitter highlighting for the editor viewport.
//!
//! The UI only receives style spans for visible lines. Parsing owns the tree
//! and runs on a dedicated worker thread so keystrokes never wait for a parse.

use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use tree_sitter::{InputEdit, Node, Parser, Point, Tree};

mod sql_grammar {
    use tree_sitter_language::LanguageFn;

    extern "C" {
        fn tree_sitter_sql() -> *const ();
    }

    pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_sql) };
}

/// Supported syntax families. C and C++ share the C-family grammar group.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LanguageId {
    Rust,
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    Json,
    Toml,
    Markdown,
    C,
    Cpp,
    Html,
    Css,
    Xml,
    Yaml,
    Shell,
    Java,
    CSharp,
    Go,
    Sql,
    Php,
}

impl LanguageId {
    /// User-facing language name for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TypeScript JSX",
            Self::Python => "Python",
            Self::Json => "JSON",
            Self::Toml => "TOML",
            Self::Markdown => "Markdown",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::Html => "HTML",
            Self::Css => "CSS",
            Self::Xml => "XML",
            Self::Yaml => "YAML",
            Self::Shell => "Shell",
            Self::Java => "Java",
            Self::CSharp => "C#",
            Self::Go => "Go",
            Self::Sql => "SQL",
            Self::Php => "PHP",
        }
    }
}

/// Detect a language from a file path. Unknown extensions return `None`.
pub fn detect(path: &Path) -> Option<LanguageId> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "rs" => Some(LanguageId::Rust),
        "js" | "mjs" | "cjs" | "jsx" => Some(LanguageId::JavaScript),
        "ts" | "mts" | "cts" => Some(LanguageId::TypeScript),
        "tsx" => Some(LanguageId::Tsx),
        "py" | "pyi" => Some(LanguageId::Python),
        "json" | "jsonc" => Some(LanguageId::Json),
        "toml" => Some(LanguageId::Toml),
        "md" | "markdown" | "mdx" => Some(LanguageId::Markdown),
        "c" | "h" => Some(LanguageId::C),
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Some(LanguageId::Cpp),
        "html" | "htm" | "xhtml" => Some(LanguageId::Html),
        "css" => Some(LanguageId::Css),
        "xml" | "xsd" | "xsl" | "xslt" | "svg" => Some(LanguageId::Xml),
        "yaml" | "yml" => Some(LanguageId::Yaml),
        "sh" | "bash" | "zsh" => Some(LanguageId::Shell),
        "java" => Some(LanguageId::Java),
        "cs" => Some(LanguageId::CSharp),
        "go" => Some(LanguageId::Go),
        "sql" => Some(LanguageId::Sql),
        "php" | "phtml" => Some(LanguageId::Php),
        _ => None,
    }
}

/// Stable syntax style identifiers; the renderer maps these to theme tokens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Style {
    Plain,
    Comment,
    Keyword,
    String,
    Number,
    Type,
    Function,
    Property,
    Constant,
    /// Terminal-style marker rendered with a filled background.
    Highlight,
    /// Terminal-style warning marker rendered with a warning background.
    Warning,
    /// Terminal-style error marker rendered with a danger background.
    Danger,
    /// Imported keyword marker with explicit ARGB colors.
    Custom {
        foreground: Option<u32>,
        background: Option<u32>,
    },
}

/// A style span in character offsets within one logical line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StyleSpan {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// Highlight spans for one visible line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineSpans {
    pub line: usize,
    pub spans: Vec<StyleSpan>,
}

/// Immutable parse request. The worker keeps the preceding tree for reparse.
pub struct SyntaxRequest {
    pub generation: u64,
    pub language: LanguageId,
    /// Global line number of the first line in `text`.
    pub base_line: usize,
    pub text: Arc<str>,
    /// Visible line range in document coordinates.
    pub visible: std::ops::Range<usize>,
}

/// Parse result for the requested viewport.
#[derive(Clone, Debug)]
pub struct SyntaxResponse {
    pub generation: u64,
    pub language: LanguageId,
    pub visible: std::ops::Range<usize>,
    pub lines: Vec<LineSpans>,
    pub parse_ms: f64,
    pub reuse_tree: bool,
}

/// Foldable syntax range in logical line coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: FoldKind,
    pub depth: u16,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FoldKind {
    Comment,
    Imports,
    Block,
    Function,
    Type,
    Region,
}

/// Full-file parse request used only for folding.
pub struct FoldRequest {
    pub generation: u64,
    pub revision: u64,
    pub language: LanguageId,
    pub text: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct FoldResponse {
    pub generation: u64,
    pub revision: u64,
    pub language: LanguageId,
    pub ranges: Vec<FoldRange>,
    pub parse_ms: f64,
}

/// Handle to the background highlighter. Dropping it stops the worker.
pub struct SyntaxService {
    requests: Option<Sender<SyntaxRequest>>,
    responses: Receiver<SyntaxResponse>,
    worker: Option<JoinHandle<()>>,
}

impl SyntaxService {
    /// Spawn one named worker thread. No async runtime is involved.
    pub fn new() -> Self {
        let (request_tx, request_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("nib-syntax".to_string())
            .spawn(move || worker_loop(request_rx, response_tx))
            .ok();
        Self {
            requests: Some(request_tx),
            responses: response_rx,
            worker,
        }
    }

    /// Queue a parse. The caller should keep at most one request in flight.
    pub fn request(&self, request: SyntaxRequest) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(request).is_ok())
    }

    /// Pull a completed result without blocking the UI thread.
    pub fn try_recv(&self) -> Option<SyntaxResponse> {
        self.responses.try_recv().ok()
    }
}

impl Default for SyntaxService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SyntaxService {
    fn drop(&mut self) {
        // Closing the only sender lets the worker leave `recv`; joining before
        // that would deadlock because the worker owns no shutdown signal.
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Dedicated folding worker. Highlighting and folding never share the UI
/// thread, and only one full-file parse can run at a time.
pub struct FoldService {
    requests: Option<Sender<FoldRequest>>,
    responses: Receiver<FoldResponse>,
    worker: Option<JoinHandle<()>>,
}

impl FoldService {
    pub fn new() -> Self {
        let (request_tx, request_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("nib-fold".to_string())
            .spawn(move || fold_worker_loop(request_rx, response_tx))
            .ok();
        Self {
            requests: Some(request_tx),
            responses: response_rx,
            worker,
        }
    }

    pub fn request(&self, request: FoldRequest) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(request).is_ok())
    }

    pub fn try_recv(&self) -> Option<FoldResponse> {
        self.responses.try_recv().ok()
    }
}

impl Default for FoldService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FoldService {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn worker_loop(requests: Receiver<SyntaxRequest>, responses: Sender<SyntaxResponse>) {
    let mut parser = Parser::new();
    let mut language = None;
    let mut tree: Option<Tree> = None;
    let mut text: Option<Arc<str>> = None;
    let mut starts: Option<(Arc<str>, Vec<usize>)> = None;

    while let Ok(request) = requests.recv() {
        if language != Some(request.language) {
            let ts_language = ts_language(request.language);
            if parser.set_language(&ts_language).is_err() {
                continue;
            }
            language = Some(request.language);
            tree = None;
            text = None;
        }

        let same_text = matches!(
            (&text, &tree),
            (Some(previous), Some(_)) if Arc::ptr_eq(previous, &request.text)
        );
        let (reuse_tree, parse_ms) = if same_text {
            (true, 0.0)
        } else {
            let reuse_tree = text.is_some() && tree.is_some();
            if let (Some(previous), Some(old_tree)) = (&text, &mut tree) {
                if !Arc::ptr_eq(previous, &request.text) {
                    if let Some(edit) = diff_edit(previous, &request.text) {
                        old_tree.edit(&edit);
                    }
                }
            }
            let started = Instant::now();
            let parsed = parser.parse(request.text.as_ref(), tree.as_ref());
            let parse_ms = started.elapsed().as_secs_f64() * 1000.0;
            let Some(parsed) = parsed else {
                continue;
            };
            tree = Some(parsed);
            text = Some(request.text.clone());
            (reuse_tree, parse_ms)
        };

        let cached_starts = starts
            .as_ref()
            .filter(|(cached, _)| Arc::ptr_eq(cached, &request.text))
            .map(|(_, starts)| starts);
        let line_starts = match cached_starts {
            Some(starts) => starts,
            None => {
                starts = Some((request.text.clone(), line_starts(request.text.as_ref())));
                &starts.as_ref().expect("line starts were just populated").1
            }
        };
        let local_start = request.visible.start.saturating_sub(request.base_line);
        let local_end = request.visible.end.saturating_sub(request.base_line);
        let mut lines = highlight_range_with_starts(
            tree.as_ref().expect("tree is present after parse"),
            request.text.as_ref(),
            local_start..local_end,
            line_starts,
        );
        for line in &mut lines {
            line.line += request.base_line;
        }
        let response = SyntaxResponse {
            generation: request.generation,
            language: request.language,
            visible: request.visible,
            lines,
            parse_ms,
            reuse_tree,
        };
        if responses.send(response).is_err() {
            break;
        }
    }
}

fn fold_worker_loop(requests: Receiver<FoldRequest>, responses: Sender<FoldResponse>) {
    const TREE_CACHE_LIMIT_BYTES: usize = 1024 * 1024;
    let mut parser = Parser::new();
    let mut language = None;
    let mut tree: Option<Tree> = None;
    let mut text: Option<Arc<str>> = None;

    while let Ok(request) = requests.recv() {
        if language != Some(request.language) {
            if parser.set_language(&ts_language(request.language)).is_err() {
                continue;
            }
            language = Some(request.language);
            tree = None;
            text = None;
        }
        if let (Some(previous), Some(old_tree)) = (&text, &mut tree) {
            if !Arc::ptr_eq(previous, &request.text) {
                if let Some(edit) = diff_edit(previous, &request.text) {
                    old_tree.edit(&edit);
                }
            }
        }
        let started = Instant::now();
        let Some(parsed) = parser.parse(request.text.as_ref(), tree.as_ref()) else {
            continue;
        };
        let parse_ms = started.elapsed().as_secs_f64() * 1000.0;
        let ranges = fold_ranges(&parsed);
        if request.text.len() <= TREE_CACHE_LIMIT_BYTES {
            tree = Some(parsed);
            text = Some(request.text);
        } else {
            tree = None;
            text = None;
        }
        if responses
            .send(FoldResponse {
                generation: request.generation,
                revision: request.revision,
                language: request.language,
                ranges,
                parse_ms,
            })
            .is_err()
        {
            break;
        }
    }
}

fn fold_ranges(tree: &Tree) -> Vec<FoldRange> {
    const LIMIT: usize = 100_000;
    let mut ranges = Vec::new();
    let mut seen = HashSet::new();
    collect_fold_ranges(tree.root_node(), 0, &mut ranges, &mut seen, LIMIT);
    ranges.sort_by(|left, right| {
        (
            left.start_line,
            std::cmp::Reverse(left.end_line),
            left.depth,
        )
            .cmp(&(
                right.start_line,
                std::cmp::Reverse(right.end_line),
                right.depth,
            ))
    });
    ranges
}

fn collect_fold_ranges(
    node: Node<'_>,
    depth: u16,
    output: &mut Vec<FoldRange>,
    seen: &mut HashSet<(usize, usize, FoldKind)>,
    limit: usize,
) {
    if output.len() >= limit {
        return;
    }
    let start_line = node.start_position().row;
    let end_position = node.end_position();
    let end_line = if end_position.column == 0 && end_position.row > start_line {
        end_position.row - 1
    } else {
        end_position.row
    };
    if end_line > start_line {
        if let Some(kind) = fold_kind(node.kind()) {
            if seen.insert((start_line, end_line, kind)) {
                output.push(FoldRange {
                    start_line,
                    end_line,
                    kind,
                    depth,
                });
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_fold_ranges(child, depth.saturating_add(1), output, seen, limit);
        if output.len() >= limit {
            break;
        }
    }
}

fn fold_kind(kind: &str) -> Option<FoldKind> {
    if kind.contains("comment") {
        return Some(FoldKind::Comment);
    }
    if kind.contains("import") || kind == "use_list" || kind == "mod_item" {
        return Some(FoldKind::Imports);
    }
    if kind.contains("function")
        || kind.contains("method")
        || kind.contains("constructor")
        || matches!(
            kind,
            "arrow_function" | "lambda" | "function_item" | "function_definition"
        )
    {
        return Some(FoldKind::Function);
    }
    if kind.contains("class")
        || kind.contains("struct")
        || kind.contains("enum")
        || kind.contains("interface")
        || kind.contains("trait")
        || kind.contains("impl")
        || kind.contains("namespace")
        || kind.contains("module")
        || matches!(
            kind,
            "type_declaration"
                | "type_spec"
                | "record_declaration"
                | "union_specifier"
                | "type_alias_declaration"
        )
    {
        return Some(FoldKind::Type);
    }
    if matches!(
        kind,
        "block"
            | "statement_block"
            | "compound_statement"
            | "declaration_list"
            | "field_declaration_list"
            | "switch_body"
            | "match_block"
            | "if_expression"
            | "if_statement"
            | "for_expression"
            | "for_statement"
            | "while_expression"
            | "while_statement"
            | "loop_expression"
            | "try_statement"
            | "with_statement"
            | "object"
            | "array"
            | "list"
            | "dictionary"
            | "argument_list"
            | "composite_literal"
            | "struct_type"
            | "interface_type"
            | "element"
            | "script_element"
            | "style_element"
            | "block_mapping"
            | "block_sequence"
            | "case_statement"
            | "keyframe_block"
            | "media_statement"
            | "rule_set"
            | "fenced_code_block"
            | "section"
            | "array_table"
    ) {
        return Some(FoldKind::Block);
    }
    if kind.contains("table") || kind.contains("section") || kind.contains("region") {
        return Some(FoldKind::Region);
    }
    None
}

fn ts_language(id: LanguageId) -> tree_sitter::Language {
    match id {
        LanguageId::Rust => tree_sitter_rust::LANGUAGE.into(),
        LanguageId::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        LanguageId::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        LanguageId::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        LanguageId::Python => tree_sitter_python::LANGUAGE.into(),
        LanguageId::Json => tree_sitter_json::LANGUAGE.into(),
        LanguageId::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
        LanguageId::Markdown => tree_sitter_md::LANGUAGE.into(),
        LanguageId::C => tree_sitter_c::LANGUAGE.into(),
        LanguageId::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        LanguageId::Html => tree_sitter_html::LANGUAGE.into(),
        LanguageId::Css => tree_sitter_css::LANGUAGE.into(),
        LanguageId::Xml => tree_sitter_xml::LANGUAGE_XML.into(),
        LanguageId::Yaml => tree_sitter_yaml::LANGUAGE.into(),
        LanguageId::Shell => tree_sitter_bash::LANGUAGE.into(),
        LanguageId::Java => tree_sitter_java::LANGUAGE.into(),
        LanguageId::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        LanguageId::Go => tree_sitter_go::LANGUAGE.into(),
        LanguageId::Sql => sql_grammar::LANGUAGE.into(),
        LanguageId::Php => tree_sitter_php::LANGUAGE_PHP.into(),
    }
}

fn diff_edit(previous: &str, next: &str) -> Option<InputEdit> {
    let old = previous.as_bytes();
    let new = next.as_bytes();
    let mut prefix = 0usize;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!previous.is_char_boundary(prefix) || !next.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut suffix = 0usize;
    while suffix < old.len().saturating_sub(prefix)
        && suffix < new.len().saturating_sub(prefix)
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!previous.is_char_boundary(old.len() - suffix)
            || !next.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    Some(InputEdit {
        start_byte: prefix,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: point_at(previous, prefix),
        old_end_position: point_at(previous, old_end),
        new_end_position: point_at(next, new_end),
    })
}

fn point_at(text: &str, byte: usize) -> Point {
    let clamped = byte.min(text.len());
    let before = &text[..clamped];
    let row = before.bytes().filter(|value| *value == b'\n').count();
    let column = before
        .rfind('\n')
        .map(|index| clamped - index - 1)
        .unwrap_or(clamped);
    Point { row, column }
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

#[cfg(test)]
fn highlight_range(tree: &Tree, text: &str, visible: std::ops::Range<usize>) -> Vec<LineSpans> {
    let starts = line_starts(text);
    highlight_range_with_starts(tree, text, visible, &starts)
}

fn highlight_range_with_starts(
    tree: &Tree,
    text: &str,
    visible: std::ops::Range<usize>,
    starts: &[usize],
) -> Vec<LineSpans> {
    if starts.is_empty() {
        return Vec::new();
    }
    let first = visible.start.min(starts.len() - 1);
    let last = visible.end.min(starts.len());
    if first >= last {
        return Vec::new();
    }
    let byte_start = starts[first];
    let byte_end = if last < starts.len() {
        starts[last]
    } else {
        text.len()
    };
    let mut raw = Vec::new();
    collect(tree.root_node(), byte_start, byte_end, &mut raw);
    raw.sort_by_key(|span| (span.start, span.end));

    let mut lines = Vec::with_capacity(last - first);
    for (line, &start) in starts.iter().enumerate().take(last).skip(first) {
        let end = text[start..]
            .find('\n')
            .map(|offset| start + offset)
            .unwrap_or(text.len());
        let mut spans: Vec<StyleSpan> = Vec::new();
        for span in &raw {
            let span_start = span.start.max(start);
            let span_end = span.end.min(end);
            if span_start >= span_end {
                continue;
            }
            let start_column = text[start..span_start].chars().count();
            let end_column = start_column + text[span_start..span_end].chars().count();
            match spans.last_mut() {
                Some(previous) if previous.end == start_column && previous.style == span.style => {
                    previous.end = end_column;
                }
                _ => spans.push(StyleSpan {
                    start: start_column,
                    end: end_column,
                    style: span.style,
                }),
            }
        }
        normalize_line_spans(&mut spans);
        lines.push(LineSpans { line, spans });
    }
    lines
}

fn normalize_line_spans(spans: &mut Vec<StyleSpan>) {
    if spans.len() < 2 {
        return;
    }
    let mut boundaries: Vec<usize> = spans
        .iter()
        .flat_map(|span| [span.start, span.end])
        .collect();
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut normalized: Vec<StyleSpan> = Vec::with_capacity(spans.len());
    for pair in boundaries.windows(2) {
        let start = pair[0];
        let end = pair[1];
        if start >= end {
            continue;
        }
        let mut winner: Option<&StyleSpan> = None;
        for span in spans.iter() {
            if span.start <= start && span.end >= end {
                let better = winner.is_none_or(|current| {
                    span.start > current.start
                        || (span.start == current.start && span.end <= current.end)
                });
                if better {
                    winner = Some(span);
                }
            }
        }
        let Some(winner) = winner else {
            continue;
        };
        if let Some(previous) = normalized.last_mut() {
            if previous.end == start && previous.style == winner.style {
                previous.end = end;
                continue;
            }
        }
        normalized.push(StyleSpan {
            start,
            end,
            style: winner.style,
        });
    }
    *spans = normalized;
}

#[derive(Clone, Copy)]
struct RawSpan {
    start: usize,
    end: usize,
    style: Style,
}

fn collect(node: Node<'_>, range_start: usize, range_end: usize, output: &mut Vec<RawSpan>) {
    if node.end_byte() <= range_start || node.start_byte() >= range_end {
        return;
    }
    let style = style_for(node);
    if style != Style::Plain {
        output.push(RawSpan {
            start: node.start_byte(),
            end: node.end_byte(),
            style,
        });
        if matches!(style, Style::Comment | Style::String) {
            return;
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect(child, range_start, range_end, output);
    }
}

fn style_for(node: Node<'_>) -> Style {
    let kind = node.kind();
    if kind.contains("comment") || kind.eq_ignore_ascii_case("comment") {
        return Style::Comment;
    }
    if kind.contains("string")
        || kind == "char_literal"
        || kind == "template_string"
        || kind == "quoted_attribute_value"
        || matches!(
            kind,
            "AttValue" | "PseudoAttValue" | "EntityValue" | "CharData"
        )
    {
        return Style::String;
    }
    if kind.contains("integer")
        || kind.contains("float")
        || kind == "number"
        || kind == "number_literal"
    {
        return Style::Number;
    }
    if matches!(
        kind,
        "true" | "false" | "null" | "none" | "nil" | "boolean" | "null_literal"
    ) {
        return Style::Constant;
    }
    if matches!(
        kind,
        "type_identifier"
            | "primitive_type"
            | "predefined_type"
            | "builtin_type"
            | "type"
            | "constructor"
            | "tag_name"
            | "class_name"
            | "id_name"
            | "namespace_name"
            | "type_parameter"
    ) {
        return Style::Type;
    }
    if matches!(
        kind,
        "attribute_name" | "property_name" | "Name" | "Attribute" | "variable_name"
    ) {
        return Style::Property;
    }
    if matches!(kind, "plain_scalar" | "flow_scalar" | "block_scalar") {
        return Style::String;
    }
    if kind.starts_with("atx_h") || kind.starts_with("setext_h") || kind == "fenced_code_block" {
        return Style::Keyword;
    }
    if node.child_count() == 0 && (is_keyword(node.kind()) || is_sql_keyword(node.kind())) {
        return Style::Keyword;
    }
    if matches!(
        kind,
        "select"
            | "from"
            | "where"
            | "insert"
            | "update"
            | "delete"
            | "create"
            | "alter"
            | "drop"
            | "join"
            | "on"
            | "group"
            | "order"
            | "having"
            | "limit"
            | "offset"
            | "union"
            | "table"
            | "index"
            | "view"
    ) {
        return Style::Keyword;
    }
    if matches!(
        kind,
        "identifier"
            | "field_identifier"
            | "property_identifier"
            | "shorthand_property_identifier"
            | "bare_key"
    ) {
        let parent = node.parent().map(|value| value.kind()).unwrap_or("");
        if parent.contains("comment") {
            return Style::Comment;
        }
        if matches!(
            parent,
            "function_item"
                | "function_definition"
                | "function_declaration"
                | "function_declarator"
                | "method_definition"
                | "method_declaration"
                | "function_expression"
                | "arrow_function"
                | "call_expression"
                | "macro_invocation"
        ) {
            return Style::Function;
        }
        if matches!(
            parent,
            "field_expression"
                | "member_expression"
                | "field_declaration"
                | "pair"
                | "property_signature"
        ) || matches!(
            kind,
            "property_identifier" | "shorthand_property_identifier" | "bare_key"
        ) {
            return Style::Property;
        }
    }
    Style::Plain
}

fn is_keyword(kind: &str) -> bool {
    matches!(
        kind,
        "fn" | "let"
            | "mut"
            | "pub"
            | "use"
            | "mod"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "return"
            | "async"
            | "await"
            | "move"
            | "ref"
            | "const"
            | "static"
            | "type"
            | "where"
            | "as"
            | "in"
            | "crate"
            | "self"
            | "super"
            | "unsafe"
            | "extern"
            | "function"
            | "var"
            | "new"
            | "class"
            | "extends"
            | "import"
            | "export"
            | "from"
            | "default"
            | "this"
            | "throw"
            | "try"
            | "catch"
            | "finally"
            | "switch"
            | "case"
            | "break"
            | "continue"
            | "def"
            | "lambda"
            | "pass"
            | "raise"
            | "with"
            | "yield"
            | "and"
            | "or"
            | "not"
            | "is"
            | "elif"
            | "except"
            | "global"
            | "nonlocal"
            | "assert"
            | "del"
            | "namespace"
            | "template"
            | "typename"
            | "virtual"
            | "override"
            | "public"
            | "private"
            | "protected"
            | "int"
            | "char"
            | "void"
            | "long"
            | "short"
            | "unsigned"
            | "signed"
            | "float"
            | "double"
            | "auto"
            | "sizeof"
            | "typedef"
            | "package"
            | "interface"
            | "implements"
            | "abstract"
            | "final"
            | "sealed"
            | "record"
            | "throws"
            | "synchronized"
            | "native"
            | "transient"
            | "volatile"
            | "instanceof"
            | "using"
            | "readonly"
            | "internal"
            | "params"
            | "base"
            | "delegate"
            | "event"
            | "lock"
            | "checked"
            | "unchecked"
            | "func"
            | "defer"
            | "go"
            | "chan"
            | "select"
            | "range"
            | "map"
            | "fallthrough"
            | "goto"
            | "echo"
            | "require"
            | "include"
            | "foreach"
            | "elseif"
            | "endif"
            | "endwhile"
            | "endfor"
            | "endforeach"
            | "dyn"
    )
}

fn is_sql_keyword(kind: &str) -> bool {
    matches!(
        kind,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "INSERT"
            | "INTO"
            | "UPDATE"
            | "DELETE"
            | "CREATE"
            | "ALTER"
            | "DROP"
            | "JOIN"
            | "ON"
            | "GROUP"
            | "ORDER"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "UNION"
            | "TABLE"
            | "INDEX"
            | "VIEW"
            | "AS"
            | "AND"
            | "OR"
            | "NOT"
            | "NULL"
            | "VALUES"
            | "SET"
            | "DISTINCT"
            | "BY"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_extensions() {
        assert_eq!(detect(Path::new("a.rs")), Some(LanguageId::Rust));
        assert_eq!(detect(Path::new("a.tsx")), Some(LanguageId::Tsx));
        assert_eq!(detect(Path::new("a.toml")), Some(LanguageId::Toml));
        assert_eq!(detect(Path::new("a.md")), Some(LanguageId::Markdown));
        assert_eq!(detect(Path::new("a.cpp")), Some(LanguageId::Cpp));
        assert_eq!(detect(Path::new("a.html")), Some(LanguageId::Html));
        assert_eq!(detect(Path::new("a.css")), Some(LanguageId::Css));
        assert_eq!(detect(Path::new("a.svg")), Some(LanguageId::Xml));
        assert_eq!(detect(Path::new("a.yml")), Some(LanguageId::Yaml));
        assert_eq!(detect(Path::new("a.sh")), Some(LanguageId::Shell));
        assert_eq!(detect(Path::new("a.java")), Some(LanguageId::Java));
        assert_eq!(detect(Path::new("a.cs")), Some(LanguageId::CSharp));
        assert_eq!(detect(Path::new("a.go")), Some(LanguageId::Go));
        assert_eq!(detect(Path::new("a.sql")), Some(LanguageId::Sql));
        assert_eq!(detect(Path::new("a.php")), Some(LanguageId::Php));
        assert_eq!(detect(Path::new("a.txt")), None);
    }

    #[test]
    fn overlapping_spans_are_flattened_with_inner_styles_winning() {
        let mut spans = vec![
            StyleSpan {
                start: 0,
                end: 10,
                style: Style::Keyword,
            },
            StyleSpan {
                start: 2,
                end: 4,
                style: Style::Type,
            },
        ];
        normalize_line_spans(&mut spans);
        assert_eq!(
            spans
                .iter()
                .map(|span| (span.start, span.end, span.style))
                .collect::<Vec<_>>(),
            vec![
                (0, 2, Style::Keyword),
                (2, 4, Style::Type),
                (4, 10, Style::Keyword),
            ]
        );
    }

    #[test]
    fn highlights_rust_keywords_strings_and_comments() {
        let text = "fn main() {\n    let name = \"nib\"; // note\n}\n";
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(text, None).unwrap();
        let lines = highlight_range(&tree, text, 0..3);
        assert!(lines[0]
            .spans
            .iter()
            .any(|span| span.style == Style::Keyword && span.start == 0));
        assert!(lines[1]
            .spans
            .iter()
            .any(|span| span.style == Style::String));
        assert!(lines[1]
            .spans
            .iter()
            .any(|span| span.style == Style::Comment));
    }

    #[test]
    fn parses_and_highlights_all_shipped_grammars() {
        let samples = [
            (
                LanguageId::Rust,
                "fn main() {\n    let value = 42; // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::JavaScript,
                "function run() {\n  const name = \"nib\"; // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::TypeScript,
                "function run(value: number): string {\n  return \"nib\"; // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::Tsx,
                "const view = <div title=\"nib\">42</div>; // note\n",
                Style::Comment,
            ),
            (
                LanguageId::Python,
                "def run():\n    name = \"nib\"  # note\n    return 42\n",
                Style::Comment,
            ),
            (
                LanguageId::Json,
                "{\"name\": \"nib\", \"count\": 42}\n",
                Style::String,
            ),
            (
                LanguageId::Toml,
                "name = \"nib\"\ncount = 42\n# note\n",
                Style::Comment,
            ),
            (
                LanguageId::Markdown,
                "# Nib\n\nParagraph with `code`.\n",
                Style::Keyword,
            ),
            (
                LanguageId::C,
                "int main(void) {\n    /* note */\n    return 42;\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::Cpp,
                "class App {\npublic:\n    int count = 42; // note\n};\n",
                Style::Comment,
            ),
            (
                LanguageId::Html,
                "<div class=\"nib\">Hello</div><!-- note -->\n",
                Style::Comment,
            ),
            (
                LanguageId::Css,
                ".nib { color: red; /* note */ }\n",
                Style::Comment,
            ),
            (
                LanguageId::Xml,
                "<?xml version=\"1.0\"?>\n<root name=\"nib\">text</root>\n",
                Style::String,
            ),
            (
                LanguageId::Yaml,
                "name: nib\nitems:\n  - one\n# note\n",
                Style::Comment,
            ),
            (
                LanguageId::Shell,
                "#!/bin/bash\nname=\"nib\" # note\necho \"$name\"\n",
                Style::Comment,
            ),
            (
                LanguageId::Java,
                "class App {\n  int value = 42; // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::CSharp,
                "class App {\n  int value = 42; // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::Go,
                "package main\nfunc run() int {\n  return 42 // note\n}\n",
                Style::Comment,
            ),
            (
                LanguageId::Sql,
                "SELECT id, name FROM users WHERE id = 1; -- note\n",
                Style::Comment,
            ),
            (
                LanguageId::Php,
                "<?php\nfunction run() { return \"nib\"; } // note\n",
                Style::Comment,
            ),
        ];

        for (language, text, expected) in samples {
            let mut parser = Parser::new();
            parser.set_language(&ts_language(language)).unwrap();
            let tree = parser.parse(text, None).unwrap();
            assert!(!tree.root_node().has_error(), "{language:?} parse error");
            let line_count = text.lines().count().max(1);
            let lines = highlight_range(&tree, text, 0..line_count);
            assert!(
                lines
                    .iter()
                    .flat_map(|line| &line.spans)
                    .any(|span| span.style == expected),
                "{language:?} did not produce {expected:?}"
            );
        }
    }

    #[test]
    fn highlights_sql_keywords_and_comments() {
        let text = "SELECT id FROM users WHERE id = 1; -- note\n";
        let mut parser = Parser::new();
        parser.set_language(&ts_language(LanguageId::Sql)).unwrap();
        let tree = parser.parse(text, None).unwrap();
        assert!(!tree.root_node().has_error());
        let lines = highlight_range(&tree, text, 0..1);
        assert!(lines[0]
            .spans
            .iter()
            .any(|span| span.style == Style::Keyword && span.start == 0 && span.end == 6));
        assert!(lines[0]
            .spans
            .iter()
            .any(|span| span.style == Style::Comment));
    }

    #[test]
    fn service_drops_after_unconsumed_request() {
        let service = SyntaxService::new();
        assert!(service.request(SyntaxRequest {
            generation: 1,
            language: LanguageId::Rust,
            base_line: 0,
            text: Arc::from("fn main() {}\n"),
            visible: 0..1,
        }));
        drop(service);
    }

    #[test]
    fn folds_functions_blocks_and_comments_across_grammars() {
        let samples = [
            (
                LanguageId::Rust,
                "fn main() {\n    if true {\n        work();\n    }\n}\n",
                0,
                4,
            ),
            (
                LanguageId::JavaScript,
                "function run() {\n  if (ready) {\n    work();\n  }\n}\n",
                0,
                4,
            ),
            (
                LanguageId::Python,
                "def run():\n    if ready:\n        work()\n    return 1\n",
                0,
                3,
            ),
            (
                LanguageId::Cpp,
                "int main() {\n  if (ready) {\n    work();\n  }\n}\n",
                0,
                4,
            ),
        ];
        for (language, text, start, end) in samples {
            let mut parser = Parser::new();
            parser.set_language(&ts_language(language)).unwrap();
            let tree = parser.parse(text, None).unwrap();
            let ranges = fold_ranges(&tree);
            assert!(
                ranges.iter().any(|range| range.kind == FoldKind::Function
                    && range.start_line == start
                    && range.end_line == end),
                "{language:?} did not fold its top-level function: {ranges:?}"
            );
        }
    }

    #[test]
    fn fold_service_scans_complete_file_not_a_viewport() {
        let service = FoldService::new();
        assert!(service.request(FoldRequest {
            generation: 7,
            revision: 3,
            language: LanguageId::Rust,
            text: Arc::from("fn outer() {\n    let x = 1;\n}\n"),
        }));
        let mut response = None;
        for _ in 0..100 {
            if let Some(value) = service.try_recv() {
                response = Some(value);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let response = response.expect("fold response");
        assert_eq!(response.generation, 7);
        assert_eq!(response.revision, 3);
        assert!(response.ranges.iter().any(|range| range.start_line == 0));
        drop(service);
    }
}
