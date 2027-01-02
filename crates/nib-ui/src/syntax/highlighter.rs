use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use gpui::{Context, HighlightStyle, SharedString, Task, Window};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope, RopeExt,
};
use ropey::LineType;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference};

use super::{SYNTAXES, compute_fold_ranges};

/// Line interval between cached `syntect` parser checkpoints.
const CHECKPOINT_STRIDE: usize = 64;
/// Maximum lines reparsed synchronously on a keystroke or initial paint.
const SYNC_LINE_BUDGET: usize = 512;
/// Documents up to this size compute highlights and folds synchronously on load.
const INITIAL_SYNC_MAX_BYTES: usize = 64 * 1024;
/// Skip `syntect` parsing on individual lines longer than this (e.g., minified JS/JSON).
const MAX_HIGHLIGHT_LINE_BYTES: usize = 16 * 1024;

type Highlights = Vec<(Range<usize>, &'static str)>;

#[derive(Clone)]
struct Checkpoint {
    line: usize,
    state: ParseState,
    scopes: ScopeStack,
}

#[derive(Default)]
struct HighlightState {
    highlights: Highlights,
    checkpoints: Vec<Checkpoint>,
    folds: Vec<FoldRange>,
    generation: u64,
}

pub(crate) struct NibSyntectHighlighter {
    language: SharedString,
    syntax: &'static SyntaxReference,
    shared: Rc<RefCell<HighlightState>>,
    bg_task: Option<Task<()>>,
}

impl NibSyntectHighlighter {
    pub(crate) fn new(language: SharedString, syntax: &'static SyntaxReference) -> Self {
        Self {
            language,
            syntax,
            shared: Rc::default(),
            bg_task: None,
        }
    }
}

impl InputHighlighter for NibSyntectHighlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let total_lines = text.lines_len();
        let next_gen = {
            let mut st = self.shared.borrow_mut();
            st.generation = st.generation.wrapping_add(1);
            st.generation
        };
        self.bg_task = None;

        if text.len() == 0 || total_lines == 0 {
            let mut st = self.shared.borrow_mut();
            st.highlights.clear();
            st.checkpoints.clear();
            st.folds.clear();
            return;
        }

        // Determine where to start parsing and whether this is an incremental edit.
        let mut is_initial_load = false;
        let (start_line, start_state, start_scopes, min_stop_line) = {
            let mut st = self.shared.borrow_mut();
            match edit {
                Some(ev) if !st.checkpoints.is_empty() => {
                    shift_highlights(&mut st.highlights, &ev);
                    shift_checkpoints(
                        &mut st.checkpoints,
                        ev.start_position.row,
                        ev.old_end_position.row,
                        ev.new_end_position.row,
                    );
                    let edit_row = ev.start_position.row.min(total_lines.saturating_sub(1));
                    let cp_idx = checkpoint_at_or_before(&st.checkpoints, edit_row);
                    let cp = &st.checkpoints[cp_idx];
                    (
                        cp.line,
                        cp.state.clone(),
                        cp.scopes.clone(),
                        ev.new_end_position.row.saturating_add(1),
                    )
                }
                _ => {
                    is_initial_load = edit.is_none() && st.checkpoints.is_empty();
                    st.highlights.clear();
                    st.checkpoints.clear();
                    st.checkpoints.push(Checkpoint {
                        line: 0,
                        state: ParseState::new(self.syntax),
                        scopes: ScopeStack::new(),
                    });
                    (
                        0,
                        ParseState::new(self.syntax),
                        ScopeStack::new(),
                        total_lines,
                    )
                }
            }
        };

        let is_full_small = is_initial_load && text.len() <= INITIAL_SYNC_MAX_BYTES;
        let line_budget = if is_full_small {
            usize::MAX
        } else {
            SYNC_LINE_BUDGET
        };

        let segment = {
            let st = self.shared.borrow();
            parse_segment(
                text,
                start_line,
                start_state,
                start_scopes,
                min_stop_line,
                &st.checkpoints,
                line_budget,
            )
        };

        let mut need_fold_sync_notify = false;
        {
            let mut st = self.shared.borrow_mut();
            splice_highlights(
                &mut st.highlights,
                segment.start_byte,
                segment.end_byte,
                segment.highlights,
            );
            merge_checkpoints(
                &mut st.checkpoints,
                segment.start_line,
                segment.stop_line,
                segment.new_checkpoints,
                segment.reached_eof || segment.converged,
                segment.end_state.clone(),
                segment.end_scopes.clone(),
            );

            if !folding {
                st.folds.clear();
            } else if text.len() <= INITIAL_SYNC_MAX_BYTES {
                let fresh = compute_fold_ranges(self.language.as_ref(), &text.to_string());
                if edit.is_some() && fresh != st.folds {
                    need_fold_sync_notify = true;
                }
                st.folds = fresh;
            }
        }

        let needs_bg_parse = !segment.reached_eof && !segment.converged;
        let needs_bg_folds = folding && text.len() > INITIAL_SYNC_MAX_BYTES;

        if needs_bg_parse || needs_bg_folds {
            let shared = self.shared.clone();
            let language = self.language.clone();
            let rope = text.clone();
            let resume_line = segment.stop_line;
            let resume_state = segment.end_state;
            let resume_scopes = segment.end_scopes;
            let existing_cps = if needs_bg_parse {
                self.shared.borrow().checkpoints.clone()
            } else {
                Vec::new()
            };

            self.bg_task = Some(cx.spawn_in(window, async move |entity, cx| {
                let (parsed_seg, folded) = cx
                    .background_executor()
                    .spawn(async move {
                        let parsed = if needs_bg_parse {
                            Some(parse_segment(
                                &rope,
                                resume_line,
                                resume_state,
                                resume_scopes,
                                min_stop_line.max(resume_line),
                                &existing_cps,
                                usize::MAX,
                            ))
                        } else {
                            None
                        };
                        let folded = if needs_bg_folds {
                            Some(compute_fold_ranges(language.as_ref(), &rope.to_string()))
                        } else {
                            None
                        };
                        (parsed, folded)
                    })
                    .await;

                let applied = {
                    let mut st = shared.borrow_mut();
                    if st.generation != next_gen {
                        false
                    } else {
                        if let Some(seg) = parsed_seg {
                            splice_highlights(
                                &mut st.highlights,
                                seg.start_byte,
                                seg.end_byte,
                                seg.highlights,
                            );
                            merge_checkpoints(
                                &mut st.checkpoints,
                                seg.start_line,
                                seg.stop_line,
                                seg.new_checkpoints,
                                seg.reached_eof || seg.converged,
                                seg.end_state,
                                seg.end_scopes,
                            );
                        }
                        if let Some(ref f) = folded {
                            st.folds = f.clone();
                        }
                        true
                    }
                };

                if applied {
                    let _ = entity.update(cx, |state, cx| {
                        if let Some(f) = folded {
                            state.apply_highlighter_fold_candidates(f, cx);
                        } else {
                            cx.notify();
                        }
                    });
                }
            }));
        } else if need_fold_sync_notify {
            let shared = self.shared.clone();
            self.bg_task = Some(cx.spawn_in(window, async move |entity, cx| {
                let folds = {
                    let st = shared.borrow();
                    if st.generation != next_gen {
                        return;
                    }
                    st.folds.clone()
                };
                let _ = entity.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folds, cx);
                });
            }));
        }
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let Some((_, final_text)) = edits.last() else {
            return;
        };
        if edits.len() == 1 {
            self.update(Some(edits[0].0), final_text, folding, window, cx);
        } else {
            self.update(None, final_text, folding, window, cx);
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let st = self.shared.borrow();
        resolve_styles(&st.highlights, range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.shared.borrow().folds.clone()
    }
}

struct ParseSegment {
    start_line: usize,
    stop_line: usize,
    start_byte: usize,
    end_byte: usize,
    highlights: Highlights,
    new_checkpoints: Vec<Checkpoint>,
    end_state: ParseState,
    end_scopes: ScopeStack,
    converged: bool,
    reached_eof: bool,
}

#[allow(clippy::too_many_arguments)]
fn parse_segment(
    text: &Rope,
    start_line: usize,
    mut state: ParseState,
    mut scopes: ScopeStack,
    min_stop_line: usize,
    existing_cps: &[Checkpoint],
    line_budget: usize,
) -> ParseSegment {
    let syntaxes = &*SYNTAXES;
    let total_lines = text.lines_len();
    let start_byte = if start_line < total_lines {
        text.line_start_offset(start_line)
    } else {
        text.len()
    };

    let mut highlights = Highlights::new();
    let mut new_checkpoints = Vec::new();
    let mut scope_names = HashMap::<Scope, Option<&'static str>>::new();
    let mut line_buf = String::new();
    let mut offset = start_byte;
    let mut line_idx = start_line;
    let mut parsed_count = 0usize;
    let mut converged = false;
    let mut next_cp_cursor = existing_cps.partition_point(|cp| cp.line <= start_line);

    let mut push = |range: Range<usize>, scopes: &ScopeStack, out: &mut Highlights| {
        if range.is_empty() {
            return;
        }
        let name = scopes
            .scopes
            .iter()
            .rev()
            .find_map(|s| *scope_names.entry(*s).or_insert_with(|| semantic_name(*s)));
        if let Some(name) = name {
            match out.last_mut() {
                Some((last, last_name)) if last.end == range.start && *last_name == name => {
                    last.end = range.end;
                }
                _ => out.push((range, name)),
            }
        }
    };

    while line_idx < total_lines {
        let slice = text.line(line_idx, LineType::LF);
        line_buf.clear();
        for chunk in slice.chunks() {
            line_buf.push_str(chunk);
        }
        if line_buf.len() <= MAX_HIGHLIGHT_LINE_BYTES
            && let Ok(ops) = state.parse_line(&line_buf, syntaxes)
        {
            let mut cursor = 0usize;
            for (index, op) in ops {
                push(offset + cursor..offset + index, &scopes, &mut highlights);
                let _ = scopes.apply(&op);
                cursor = index;
            }
            push(
                offset + cursor..offset + line_buf.len(),
                &scopes,
                &mut highlights,
            );
        }
        offset += line_buf.len();
        line_idx += 1;
        parsed_count += 1;

        // Check convergence against the next pre-existing checkpoint past the edited lines.
        while next_cp_cursor < existing_cps.len() && existing_cps[next_cp_cursor].line < line_idx {
            next_cp_cursor += 1;
        }
        if line_idx >= min_stop_line
            && next_cp_cursor < existing_cps.len()
            && existing_cps[next_cp_cursor].line == line_idx
        {
            let target = &existing_cps[next_cp_cursor];
            if state == target.state && scopes == target.scopes {
                converged = true;
                break;
            }
        }

        if line_idx < total_lines
            && line_idx
                .saturating_sub(start_line)
                .is_multiple_of(CHECKPOINT_STRIDE)
        {
            new_checkpoints.push(Checkpoint {
                line: line_idx,
                state: state.clone(),
                scopes: scopes.clone(),
            });
        }

        if parsed_count >= line_budget && line_idx >= min_stop_line {
            break;
        }
    }

    let reached_eof = line_idx >= total_lines;
    ParseSegment {
        start_line,
        stop_line: line_idx,
        start_byte,
        end_byte: offset,
        highlights,
        new_checkpoints,
        end_state: state,
        end_scopes: scopes,
        converged,
        reached_eof,
    }
}

fn checkpoint_at_or_before(checkpoints: &[Checkpoint], line: usize) -> usize {
    let idx = checkpoints.partition_point(|cp| cp.line <= line);
    idx.saturating_sub(1)
}

fn shift_checkpoints(
    checkpoints: &mut Vec<Checkpoint>,
    start_row: usize,
    old_end_row: usize,
    new_end_row: usize,
) {
    let line_delta = new_end_row as isize - old_end_row as isize;
    checkpoints.retain_mut(|cp| {
        if cp.line == 0 || cp.line <= start_row {
            true
        } else if cp.line > old_end_row {
            cp.line = cp.line.saturating_add_signed(line_delta);
            true
        } else {
            false
        }
    });
}

fn merge_checkpoints(
    checkpoints: &mut Vec<Checkpoint>,
    start_line: usize,
    stop_line: usize,
    fresh: Vec<Checkpoint>,
    converged_or_eof: bool,
    end_state: ParseState,
    end_scopes: ScopeStack,
) {
    checkpoints.retain(|cp| {
        cp.line == 0
            || cp.line <= start_line
            || if converged_or_eof {
                cp.line >= stop_line
            } else {
                cp.line > stop_line
            }
    });
    let insert_at = checkpoints.partition_point(|cp| cp.line <= start_line);
    let mut additions = Vec::with_capacity(fresh.len() + 1);
    for cp in fresh {
        if cp.line > start_line && cp.line < stop_line {
            additions.push(cp);
        }
    }
    if !converged_or_eof && stop_line > start_line {
        additions.push(Checkpoint {
            line: stop_line,
            state: end_state,
            scopes: end_scopes,
        });
    }
    checkpoints.splice(insert_at..insert_at, additions);
}

fn shift_highlights(highlights: &mut Highlights, edit: &InputEdit) {
    let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
    highlights.retain_mut(|(range, _)| {
        if range.end <= edit.start_byte {
            true
        } else if range.start >= edit.old_end_byte {
            range.start = range.start.saturating_add_signed(delta);
            range.end = range.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
}

fn splice_highlights(
    highlights: &mut Highlights,
    start_byte: usize,
    end_byte: usize,
    fresh: Highlights,
) {
    if start_byte >= end_byte {
        return;
    }
    let first = highlights.partition_point(|(r, _)| r.end <= start_byte);
    let mut last = first;
    while last < highlights.len() && highlights[last].0.start < end_byte {
        last += 1;
    }

    let mut replacement = Vec::with_capacity(fresh.len() + 2);
    if first < last {
        let (first_range, first_name) = &highlights[first];
        if first_range.start < start_byte {
            replacement.push((first_range.start..start_byte, *first_name));
        }
    }
    replacement.extend(fresh);
    if first < last {
        let (last_range, last_name) = &highlights[last - 1];
        if last_range.end > end_byte {
            replacement.push((end_byte..last_range.end, *last_name));
        }
    }
    highlights.splice(first..last, replacement);
}

fn resolve_styles(
    highlights: &[(Range<usize>, &'static str)],
    range: &Range<usize>,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let first = highlights.partition_point(|(h, _)| h.end <= range.start);
    let mut runs = Vec::new();
    let mut cursor = range.start;

    for (highlight, name) in &highlights[first..] {
        if highlight.start >= range.end {
            break;
        }
        let start = highlight.start.max(range.start);
        let end = highlight.end.min(range.end);
        if start >= end || end <= cursor {
            continue;
        }
        if cursor < start {
            runs.push((cursor..start, HighlightStyle::default()));
        }
        runs.push((start..end, resolver.style(name).unwrap_or_default()));
        cursor = end;
    }

    if cursor < range.end {
        runs.push((cursor..range.end, HighlightStyle::default()));
    }
    runs
}

/// Maps TextMate scopes to gpui-component's semantic highlight theme names.
fn semantic_name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };

    let name = if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("invalid")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    } else if is("comment.block.documentation") || is("comment.line.documentation") {
        "comment.doc"
    } else if is("comment") {
        "comment"
    } else if is("constant.character.escape") {
        "string.escape"
    } else if is("string.regexp") {
        "string.regex"
    } else if is("string") {
        "string"
    } else if is("constant.numeric") {
        "number"
    } else if is("constant.language.boolean") {
        "boolean"
    } else if is("constant") || is("support.constant") || is("entity.name.constant") {
        "constant"
    } else if is("keyword.operator") {
        "operator"
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        "preproc"
    } else if is("keyword") || is("storage.modifier") {
        "keyword"
    } else if is("storage.type") {
        if scope.split('.').skip(2).any(|part| {
            matches!(
                part,
                "class"
                    | "enum"
                    | "function"
                    | "impl"
                    | "interface"
                    | "module"
                    | "namespace"
                    | "struct"
                    | "trait"
                    | "type"
                    | "let"
                    | "var"
                    | "const"
            )
        }) {
            "keyword"
        } else {
            "type"
        }
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("meta.function-call")
    {
        "function"
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        "type"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name.label") {
        "label"
    } else if is("entity.name.section") || is("markup.heading") {
        "title"
    } else if is("variable.language") {
        "variable.special"
    } else if is("variable.other.member")
        || is("variable.other.property")
        || is("support.variable.property")
        || is("meta.mapping.key")
    {
        "property"
    } else if is("variable") {
        "variable"
    } else if is("markup.bold") {
        "emphasis.strong"
    } else if is("markup.italic") {
        "emphasis"
    } else if is("markup.underline.link") {
        "link_uri"
    } else if is("markup.raw") {
        "text.literal"
    } else if is("markup.list") {
        "punctuation.list_marker"
    } else if is("punctuation.section") || is("punctuation.definition.block") {
        "punctuation.bracket"
    } else if is("punctuation.separator") || is("punctuation.terminator") {
        "punctuation.delimiter"
    } else if is("punctuation") {
        "punctuation"
    } else {
        return None;
    };
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{CommentStyle, NibSyntaxContextProvider, compute_fold_ranges, find_syntax};
    use gpui_base::input::{Point, SyntaxContext, SyntaxContextProvider};

    fn full_parse(language: &str, text: &str) -> Highlights {
        let syntax = find_syntax(language).expect("known language");
        let rope = Rope::from(text);
        parse_segment(
            &rope,
            0,
            ParseState::new(syntax),
            ScopeStack::new(),
            rope.lines_len(),
            &[],
            usize::MAX,
        )
        .highlights
    }

    #[test]
    fn incremental_checkpoint_parse_matches_full_parse() {
        let mut src = String::new();
        for i in 0..220 {
            src.push_str(&format!("fn f{i}() {{ let x = {i}; }}\n"));
        }
        let syntax = find_syntax("rust").expect("rust syntax");
        let rope0 = Rope::from(src.as_str());
        let init = parse_segment(
            &rope0,
            0,
            ParseState::new(syntax),
            ScopeStack::new(),
            rope0.lines_len(),
            &[],
            usize::MAX,
        );
        let mut highlights = init.highlights;
        let mut cps = vec![Checkpoint {
            line: 0,
            state: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        }];
        merge_checkpoints(
            &mut cps,
            0,
            init.stop_line,
            init.new_checkpoints,
            true,
            init.end_state,
            init.end_scopes,
        );
        assert!(cps.len() >= 4, "expected checkpoints across 220 lines");

        // Edit line 80: insert a new line + string literal.
        let edit_row = 80usize;
        let start_byte = rope0.line_start_offset(edit_row);
        let old_str = "fn f80() { let x = 80; }\n";
        let new_str = "fn f80() {\n    let s = \"hello\";\n}\n";
        let mut edited = src.clone();
        edited.replace_range(start_byte..start_byte + old_str.len(), new_str);
        let rope1 = Rope::from(edited.as_str());
        let ev = InputEdit {
            start_byte,
            old_end_byte: start_byte + old_str.len(),
            new_end_byte: start_byte + new_str.len(),
            start_position: Point::new(edit_row, 0),
            old_end_position: Point::new(edit_row + 1, 0),
            new_end_position: Point::new(edit_row + 3, 0),
        };
        shift_highlights(&mut highlights, &ev);
        shift_checkpoints(
            &mut cps,
            ev.start_position.row,
            ev.old_end_position.row,
            ev.new_end_position.row,
        );
        let cp_idx = checkpoint_at_or_before(&cps, edit_row);
        let cp = &cps[cp_idx];
        let seg = parse_segment(
            &rope1,
            cp.line,
            cp.state.clone(),
            cp.scopes.clone(),
            ev.new_end_position.row + 1,
            &cps,
            SYNC_LINE_BUDGET,
        );
        assert!(
            seg.converged,
            "single-function edit must converge at the next checkpoint"
        );
        splice_highlights(
            &mut highlights,
            seg.start_byte,
            seg.end_byte,
            seg.highlights,
        );

        let expected = full_parse("rust", &edited);
        assert_eq!(highlights, expected);
    }

    #[test]
    fn markdown_folding_covers_frontmatter_headings_and_fences() {
        let md = "\
---
title: Demo
---
# H1
intro

## H2
text
```rust
fn main() {
    println!(\"hi\");
}
```
# Inside fence? no, closed above
body
";
        let folds = compute_fold_ranges("markdown", md);
        assert!(folds.contains(&FoldRange::new(0, 2)), "{folds:?}");
        assert!(folds.contains(&FoldRange::new(3, 12)), "{folds:?}");
        assert!(folds.contains(&FoldRange::new(6, 12)), "{folds:?}");
        assert!(folds.contains(&FoldRange::new(8, 12)), "{folds:?}");
        assert!(folds.contains(&FoldRange::new(13, 14)), "{folds:?}");
    }

    #[test]
    fn markdown_heading_ignores_hash_inside_code_fence() {
        let md = "# Top\n```bash\n# not a heading\necho hi\n```\nafter\n";
        let folds = compute_fold_ranges("markdown", md);
        assert!(folds.contains(&FoldRange::new(0, 5)), "{folds:?}");
        assert!(folds.contains(&FoldRange::new(1, 4)), "{folds:?}");
        assert!(!folds.iter().any(|r| r.start_line == 2), "{folds:?}");
    }

    #[test]
    fn python_and_yaml_indent_folding() {
        let py = "def foo():\n    if True:\n        return 1\n    return 2\n\nx = 0\n";
        let py_folds = compute_fold_ranges("python", py);
        assert!(py_folds.contains(&FoldRange::new(0, 3)), "{py_folds:?}");
        assert!(py_folds.contains(&FoldRange::new(1, 2)), "{py_folds:?}");

        let yml = "server:\n  host: localhost\n  port: 8080\n# comment\nclient:\n  timeout: 5\n";
        let yml_folds = compute_fold_ranges("yaml", yml);
        assert!(yml_folds.contains(&FoldRange::new(0, 2)), "{yml_folds:?}");
        assert!(yml_folds.contains(&FoldRange::new(4, 5)), "{yml_folds:?}");
    }

    #[test]
    fn brace_folding_handles_block_sql_comments_and_rust_lifetimes() {
        let rs = "fn f<'a>(x: &'a str) {\n    /* } */\n    let c = '}';\n}\n";
        let rs_folds = compute_fold_ranges("rust", rs);
        assert_eq!(rs_folds, vec![FoldRange::new(0, 3)]);

        let sql = "CREATE TABLE t {\n-- }\n/* } */\nid INT\n}\n";
        let sql_folds = compute_fold_ranges("sql", sql);
        assert_eq!(sql_folds, vec![FoldRange::new(0, 4)]);

        let style = CommentStyle::for_language("sql");
        assert!(style.double_dash && style.block_slash_star && !style.slash_slash);
    }

    #[test]
    fn syntax_context_detects_strings_line_comments_block_comments_and_lifetimes() {
        let rs_src = "fn f<'a>(s: &'a str) {\n    let x = \"hi\"; // note\n    /* multi\n       line */\n    let y = 1;\n}\n";
        let rs_rope = Rope::from(rs_src);
        let rs_ctx = NibSyntaxContextProvider::for_language("rust");

        let after_lifetime = rs_src.find("str)").unwrap();
        assert_eq!(
            rs_ctx.context_at(&rs_rope, after_lifetime),
            SyntaxContext::Code
        );

        let in_string = rs_src.find("hi").unwrap();
        assert_eq!(
            rs_ctx.context_at(&rs_rope, in_string),
            SyntaxContext::String
        );

        let in_line_comment = rs_src.find("note").unwrap();
        assert_eq!(
            rs_ctx.context_at(&rs_rope, in_line_comment),
            SyntaxContext::Comment
        );

        let in_block_comment = rs_src.find("line").unwrap();
        assert_eq!(
            rs_ctx.context_at(&rs_rope, in_block_comment),
            SyntaxContext::Comment
        );

        let after_block_comment = rs_src.find("let y").unwrap();
        assert_eq!(
            rs_ctx.context_at(&rs_rope, after_block_comment),
            SyntaxContext::Code
        );

        let sql_src = "SELECT 'a' -- tail comment\n";
        let sql_rope = Rope::from(sql_src);
        let sql_ctx = NibSyntaxContextProvider::for_language("sql");
        assert_eq!(
            sql_ctx.context_at(&sql_rope, sql_src.find('a').unwrap()),
            SyntaxContext::String
        );
        assert_eq!(
            sql_ctx.context_at(&sql_rope, sql_src.find("tail").unwrap()),
            SyntaxContext::Comment
        );
    }

    #[test]
    fn non_converged_segment_overwrites_stale_checkpoint_at_stop_line() {
        let mut src = String::new();
        for i in 0..160 {
            src.push_str(&format!("fn f{i}() {{ let x = {i}; }}\n"));
        }
        let syntax = find_syntax("rust").expect("rust syntax");
        let rope0 = Rope::from(src.as_str());
        let init = parse_segment(
            &rope0,
            0,
            ParseState::new(syntax),
            ScopeStack::new(),
            rope0.lines_len(),
            &[],
            usize::MAX,
        );
        let mut cps = vec![Checkpoint {
            line: 0,
            state: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        }];
        merge_checkpoints(
            &mut cps,
            0,
            init.stop_line,
            init.new_checkpoints,
            true,
            init.end_state,
            init.end_scopes,
        );

        // Open an unclosed block comment at line 0 so line 65 state must change.
        let edited = format!("/*\n{src}");
        let rope1 = Rope::from(edited.as_str());
        shift_checkpoints(&mut cps, 0, 0, 1);
        let seg = parse_segment(
            &rope1,
            0,
            ParseState::new(syntax),
            ScopeStack::new(),
            2,
            &cps,
            65,
        );
        assert!(!seg.converged && !seg.reached_eof);
        let stale_cp = cps.iter().find(|cp| cp.line == seg.stop_line).cloned();
        assert!(stale_cp.is_some(), "expected stale checkpoint at stop_line");
        merge_checkpoints(
            &mut cps,
            seg.start_line,
            seg.stop_line,
            seg.new_checkpoints,
            false,
            seg.end_state.clone(),
            seg.end_scopes.clone(),
        );
        let updated = cps
            .iter()
            .find(|cp| cp.line == seg.stop_line)
            .expect("updated checkpoint");
        assert_eq!(updated.state, seg.end_state);
        assert_eq!(updated.scopes, seg.end_scopes);
        assert_ne!(updated.scopes, stale_cp.unwrap().scopes);
    }

    #[test]
    fn oversized_line_is_skipped_by_parse_segment() {
        let huge = format!(
            "let x = \"{}\";\n",
            "a".repeat(MAX_HIGHLIGHT_LINE_BYTES + 16)
        );
        let src = format!("{huge}let y = 1;\n");
        let highlights = full_parse("rust", &src);
        assert!(
            highlights.iter().all(|(r, _)| r.start >= huge.len()),
            "oversized line must be left unstyled: {highlights:?}"
        );
        assert!(
            highlights.iter().any(|(r, _)| r.start >= huge.len()),
            "following normal line must still be highlighted"
        );
    }

    #[test]
    fn semantic_name_distinguishes_storage_type_keywords_and_types() {
        let kw = Scope::new("storage.type.function.rust").unwrap();
        let ty = Scope::new("storage.type.numeric.rust").unwrap();
        let ty_kw = Scope::new("storage.type.type.rust").unwrap();
        assert_eq!(semantic_name(kw), Some("keyword"));
        assert_eq!(semantic_name(ty), Some("type"));
        assert_eq!(semantic_name(ty_kw), Some("keyword"));
    }

    #[test]
    fn canonical_language_keeps_jsonc_and_scss_distinct() {
        assert_eq!(crate::syntax::canonical_language("jsonc"), "jsonc");
        assert_eq!(crate::syntax::canonical_language("scss"), "scss");
        assert!(find_syntax("jsonc").is_some());
        assert!(find_syntax("scss").is_some());
        assert!(CommentStyle::for_language("jsonc").slash_slash);
        assert!(CommentStyle::for_language("scss").slash_slash);
    }

    #[test]
    fn nested_block_comments_raw_strings_go_backticks_and_sql_quotes() {
        let rs = "fn f() {\n    /* outer /* inner */ } */\n    let s = r#\" } \"#;\n    let b = br\"}\";\n}\n";
        assert_eq!(compute_fold_ranges("rust", rs), vec![FoldRange::new(0, 4)]);

        let kt = "fun f() {\n    /* outer /* inner */ } */\n}\n";
        assert_eq!(
            compute_fold_ranges("kotlin", kt),
            vec![FoldRange::new(0, 2)]
        );

        let sw = "func f() {\n    /* outer /* inner */ } */\n}\n";
        assert_eq!(compute_fold_ranges("swift", sw), vec![FoldRange::new(0, 2)]);

        let go = "func f() {\n    s := `\\`; t := `}`\n}\n";
        assert_eq!(compute_fold_ranges("go", go), vec![FoldRange::new(0, 2)]);

        let sql = "BEGIN {\n    SELECT 'it''s } still string', '\\';\n}\n";
        assert_eq!(compute_fold_ranges("sql", sql), vec![FoldRange::new(0, 2)]);

        let rs_ctx = NibSyntaxContextProvider::for_language("rust");
        let nested_src =
            "/* a /* b */ still comment */\nlet x = br#\"\ninside raw\n\"#;\nlet y = 1;\n";
        let nested_rope = Rope::from(nested_src);
        assert_eq!(
            rs_ctx.context_at(&nested_rope, nested_src.find("still").unwrap()),
            SyntaxContext::Comment
        );
        assert_eq!(
            rs_ctx.context_at(&nested_rope, nested_src.find("inside raw").unwrap()),
            SyntaxContext::String
        );
        assert_eq!(
            rs_ctx.context_at(&nested_rope, nested_src.find("let y").unwrap()),
            SyntaxContext::Code
        );

        let sql_ctx = NibSyntaxContextProvider::for_language("sql");
        let sql_src = "SELECT 'it''s still str' AS ok\n";
        let sql_rope = Rope::from(sql_src);
        assert_eq!(
            sql_ctx.context_at(&sql_rope, sql_src.find("still").unwrap()),
            SyntaxContext::String
        );
        assert_eq!(
            sql_ctx.context_at(&sql_rope, sql_src.find("AS ok").unwrap()),
            SyntaxContext::Code
        );
    }

    #[test]
    fn python_tab_stops_and_yaml_zero_indent_sequences() {
        // 1 tab = 8 cols in Python, so 4 spaces + 1 tab = 8 cols (sibling of 1 tab).
        let py = "def f():\n\tx = 1\n    \ty = 2\n        z = 3\n";
        let py_folds = compute_fold_ranges("python", py);
        assert_eq!(py_folds, vec![FoldRange::new(0, 3)], "{py_folds:?}");

        let yml = "items:\n- one\n- two\nother: 1\n";
        let yml_folds = compute_fold_ranges("yaml", yml);
        assert_eq!(yml_folds, vec![FoldRange::new(0, 2)], "{yml_folds:?}");
    }

    #[test]
    fn context_lookback_survives_huge_older_line() {
        let huge_line = format!("// {}\n", "x".repeat(40 * 1024));
        let src = format!("{huge_line}/* start\nstill in comment\n");
        let rope = Rope::from(src.as_str());
        let ctx = NibSyntaxContextProvider::for_language("rust");
        assert_eq!(
            ctx.context_at(&rope, src.find("still").unwrap()),
            SyntaxContext::Comment
        );
    }

    #[test]
    fn rust_char_literal_validation_and_markdown_frontmatter_blank_line() {
        use crate::syntax::context::rust_char_literal_end;
        assert_eq!(rust_char_literal_end(b"'\\n'", 0), Some(4));
        assert_eq!(rust_char_literal_end(b"'\\x7f'", 0), Some(6));
        assert_eq!(rust_char_literal_end(b"'\\u{1234}'", 0), Some(10));
        assert_eq!(rust_char_literal_end(b"'\\a'", 0), None);
        assert_eq!(rust_char_literal_end(b"'\\u{}'", 0), None);

        let md = "---\n\nbody\n---\n# H1\ntext\n";
        let folds = compute_fold_ranges("markdown", md);
        assert!(
            !folds.iter().any(|r| r.start_line == 0),
            "blank line after --- must not fold as frontmatter: {folds:?}"
        );
        assert!(folds.contains(&FoldRange::new(4, 5)), "{folds:?}");
    }
}
