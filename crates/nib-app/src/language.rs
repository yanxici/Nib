use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use nib_syntax::{Style, StyleSpan};

#[derive(Clone, Debug)]
pub struct UdlLanguage {
    pub name: String,
    pub extensions: Vec<String>,
    pub line_comment: Option<String>,
    pub block_comment_start: Option<String>,
    pub block_comment_end: Option<String>,
    pub keywords: HashSet<String>,
    pub types: HashSet<String>,
    pub constants: HashSet<String>,
    pub string_delimiters: Vec<char>,
    pub number_highlight: bool,
}

#[derive(Default)]
pub struct LanguageRegistry {
    loaded: bool,
    languages: Vec<UdlLanguage>,
    errors: Vec<String>,
    error_reported: bool,
}

impl LanguageRegistry {
    pub fn detect(&mut self, path: &Path) -> Option<UdlLanguage> {
        self.ensure_loaded();
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        self.languages
            .iter()
            .find(|language| {
                language
                    .extensions
                    .iter()
                    .any(|candidate| candidate == &extension)
            })
            .cloned()
    }

    pub fn take_error(&mut self) -> Option<String> {
        if self.error_reported || self.errors.is_empty() {
            return None;
        }
        self.error_reported = true;
        Some(format!(
            "以下自定义语言配置加载失败，已回退为纯文本：\n{}",
            self.errors.join("\n")
        ))
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let Some(directory) = languages_directory() else {
            return;
        };
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
            })
            .collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            match fs::read_to_string(&path)
                .map_err(|error| error.to_string())
                .and_then(|text| parse_udl(&text))
            {
                Ok(language) => self.languages.push(language),
                Err(error) => self.errors.push(format!("{name}: {error}")),
            }
        }
        self.languages
            .sort_by(|left, right| left.name.cmp(&right.name));
    }
}

impl UdlLanguage {
    pub fn lex_lines(
        &self,
        lines: impl IntoIterator<Item = (usize, String)>,
    ) -> HashMap<usize, Vec<StyleSpan>> {
        let mut output = HashMap::new();
        let mut in_block_comment = false;
        for (line_number, line) in lines {
            let spans = self.lex_line(&line, &mut in_block_comment);
            output.insert(line_number, spans);
        }
        output
    }

    fn lex_line(&self, line: &str, in_block_comment: &mut bool) -> Vec<StyleSpan> {
        let chars: Vec<char> = line.chars().collect();
        let mut spans = Vec::new();
        let mut index = 0usize;
        while index < chars.len() {
            if *in_block_comment {
                if let Some(end) = self.block_comment_end.as_deref() {
                    if let Some(offset) = find_at(&chars, index, end) {
                        let end_index = offset + end.chars().count();
                        push_span(&mut spans, index, end_index, Style::Comment);
                        *in_block_comment = false;
                        index = end_index;
                        continue;
                    }
                }
                push_span(&mut spans, index, chars.len(), Style::Comment);
                break;
            }
            if let Some(start) = self.block_comment_start.as_deref() {
                if starts_at(&chars, index, start) {
                    let start_len = start.chars().count();
                    if let Some(end) = self.block_comment_end.as_deref() {
                        if let Some(offset) = find_at(&chars, index + start_len, end) {
                            let end_index = offset + end.chars().count();
                            push_span(&mut spans, index, end_index, Style::Comment);
                            index = end_index;
                            continue;
                        }
                    }
                    push_span(&mut spans, index, chars.len(), Style::Comment);
                    *in_block_comment = true;
                    break;
                }
            }
            if let Some(comment) = self.line_comment.as_deref() {
                if starts_at(&chars, index, comment) {
                    push_span(&mut spans, index, chars.len(), Style::Comment);
                    break;
                }
            }
            if self.string_delimiters.contains(&chars[index]) {
                let delimiter = chars[index];
                let start = index;
                index += 1;
                while index < chars.len() {
                    if chars[index] == '\\' {
                        index = (index + 2).min(chars.len());
                        continue;
                    }
                    if chars[index] == delimiter {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
                push_span(&mut spans, start, index, Style::String);
                continue;
            }
            if self.number_highlight && chars[index].is_ascii_digit() {
                let start = index;
                index += 1;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric()
                        || matches!(chars[index], '.' | '_' | 'x' | 'X'))
                {
                    index += 1;
                }
                push_span(&mut spans, start, index, Style::Number);
                continue;
            }
            if is_identifier_start(chars[index]) {
                let start = index;
                index += 1;
                while index < chars.len() && is_identifier_continue(chars[index]) {
                    index += 1;
                }
                let word: String = chars[start..index].iter().collect();
                let style = if self.constants.contains(&word) {
                    Some(Style::Constant)
                } else if self.types.contains(&word) {
                    Some(Style::Type)
                } else if self.keywords.contains(&word) {
                    Some(Style::Keyword)
                } else {
                    None
                };
                if let Some(style) = style {
                    push_span(&mut spans, start, index, style);
                }
                continue;
            }
            index += 1;
        }
        spans
    }
}

fn push_span(spans: &mut Vec<StyleSpan>, start: usize, end: usize, style: Style) {
    if start >= end {
        return;
    }
    if let Some(previous) = spans.last_mut() {
        if previous.end == start && previous.style == style {
            previous.end = end;
            return;
        }
    }
    spans.push(StyleSpan { start, end, style });
}

fn starts_at(chars: &[char], index: usize, pattern: &str) -> bool {
    for (offset, character) in (index..).zip(pattern.chars()) {
        if chars.get(offset) != Some(&character) {
            return false;
        }
    }
    true
}

fn find_at(chars: &[char], from: usize, pattern: &str) -> Option<usize> {
    (from..chars.len()).find(|index| starts_at(chars, *index, pattern))
}

fn is_identifier_start(character: char) -> bool {
    character == '_' || character.is_alphabetic()
}

fn is_identifier_continue(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

fn parse_udl(text: &str) -> Result<UdlLanguage, String> {
    let mut values: HashMap<String, String> = HashMap::new();
    let mut pending_key: Option<String> = None;
    let mut pending = String::new();
    for line in text.lines() {
        let trimmed = strip_comment(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(key) = &pending_key {
            pending.push(' ');
            pending.push_str(trimmed);
            if bracket_balance(&pending) == 0 {
                values.insert(key.clone(), pending.trim().to_string());
                pending_key = None;
                pending.clear();
            }
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if value.starts_with('[') && bracket_balance(value) > 0 {
            pending_key = Some(key);
            pending.push_str(value);
        } else {
            values.insert(key, value.to_string());
        }
    }
    if let Some(key) = pending_key {
        return Err(format!("{key} 数组未闭合"));
    }
    let name = values
        .get("name")
        .and_then(|value| parse_string(value))
        .ok_or_else(|| "缺少 name".to_string())?;
    let extensions = values
        .get("extensions")
        .map(|value| parse_string_array(value))
        .unwrap_or_default()
        .into_iter()
        .map(|extension| extension.trim_start_matches('.').to_ascii_lowercase())
        .filter(|extension| !extension.is_empty())
        .collect::<Vec<_>>();
    if extensions.is_empty() {
        return Err("extensions 不能为空".to_string());
    }
    let line_comment = values
        .get("line_comment")
        .and_then(|value| parse_string(value))
        .filter(|value| !value.is_empty());
    let block_comment_start = values
        .get("block_comment_start")
        .and_then(|value| parse_string(value))
        .filter(|value| !value.is_empty());
    let block_comment_end = values
        .get("block_comment_end")
        .and_then(|value| parse_string(value))
        .filter(|value| !value.is_empty());
    if block_comment_start.is_some() != block_comment_end.is_some() {
        return Err("block_comment_start/end 必须成对配置".to_string());
    }
    let string_delimiters = values
        .get("string_delimiters")
        .map(|value| parse_string_array(value))
        .unwrap_or_else(|| vec!["\"".to_string(), "'".to_string()])
        .into_iter()
        .filter_map(|value| value.chars().next())
        .collect();
    let number_highlight = values
        .get("number_highlight")
        .map(|value| !value.eq_ignore_ascii_case("false"))
        .unwrap_or(true);
    Ok(UdlLanguage {
        name,
        extensions,
        line_comment,
        block_comment_start,
        block_comment_end,
        keywords: values
            .get("keywords")
            .map(|value| parse_string_array(value).into_iter().collect())
            .unwrap_or_default(),
        types: values
            .get("types")
            .map(|value| parse_string_array(value).into_iter().collect())
            .unwrap_or_default(),
        constants: values
            .get("constants")
            .map(|value| parse_string_array(value).into_iter().collect())
            .unwrap_or_default(),
        string_delimiters,
        number_highlight,
    })
}

fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if matches!(character, '"' | '\'') {
            if quote == Some(character) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(character);
            }
            continue;
        }
        if character == '#' && quote.is_none() {
            return &line[..index];
        }
    }
    line
}

fn bracket_balance(value: &str) -> i32 {
    let mut balance = 0;
    let mut quote = None;
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if matches!(character, '"' | '\'') {
            if quote == Some(character) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(character);
            }
            continue;
        }
        if quote.is_some() {
            continue;
        }
        match character {
            '[' => balance += 1,
            ']' => balance -= 1,
            _ => {}
        }
    }
    balance
}

fn parse_string(value: &str) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let mut output = String::new();
    let mut escaped = false;
    for character in value[quote.len_utf8()..].chars() {
        if escaped {
            output.push(match character {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == quote {
            return Some(output);
        }
        output.push(character);
    }
    None
}

fn parse_string_array(value: &str) -> Vec<String> {
    let mut output = Vec::new();
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if !matches!(chars[index], '"' | '\'') {
            index += 1;
            continue;
        }
        let quote = chars[index];
        index += 1;
        let mut item = String::new();
        while index < chars.len() {
            let character = chars[index];
            index += 1;
            if character == '\\' {
                if let Some(next) = chars.get(index).copied() {
                    item.push(match next {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                    index += 1;
                }
                continue;
            }
            if character == quote {
                break;
            }
            item.push(character);
        }
        output.push(item);
    }
    output
}

fn languages_directory() -> Option<PathBuf> {
    let base = if let Some(portable) = portable_base() {
        portable
    } else {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))?
            .join("Nib")
    };
    Some(base.join("languages"))
}

fn portable_base() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    directory
        .join("portable.ini")
        .is_file()
        .then(|| directory.join("NibData"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_udl_toml_and_lexes_keywords_strings_and_numbers() {
        let language = parse_udl(
            r##"
name = "NibLang"
extensions = [".nib", ".nb"]
line_comment = "#"
block_comment_start = "/*"
block_comment_end = "*/"
keywords = ["if", "else", "func"]
types = ["Text"]
constants = ["true"]
string_delimiters = ["\"", "'"]
number_highlight = true
"##,
        )
        .unwrap();
        assert_eq!(language.name, "NibLang");
        assert_eq!(language.extensions, vec!["nib", "nb"]);
        let mut block = false;
        let spans = language.lex_line("func Text(x = 42, s = \"ok\") # note", &mut block);
        assert!(spans
            .iter()
            .any(|span| span.style == Style::Keyword && span.start == 0));
        assert!(spans.iter().any(|span| span.style == Style::Type));
        assert!(spans.iter().any(|span| span.style == Style::Number));
        assert!(spans.iter().any(|span| span.style == Style::String));
        assert!(spans.iter().any(|span| span.style == Style::Comment));
    }

    #[test]
    fn rejects_incomplete_udl_configuration() {
        assert!(parse_udl("name = \"Broken\"\n").is_err());
        assert!(parse_udl(
            "name = \"Broken\"\nextensions = [\"bad\"]\nblock_comment_start = \"/*\"\n"
        )
        .is_err());
        assert!(parse_udl("name = \"Broken\"\nextensions = [\"bad\"\nkeywords = []\n").is_err());
    }

    #[test]
    fn registry_detects_extensions_only_after_first_use() {
        let mut registry = LanguageRegistry::default();
        assert!(!registry.loaded);
        let _ = registry.detect(Path::new("unknown.zzz"));
        assert!(registry.loaded);
    }
}
