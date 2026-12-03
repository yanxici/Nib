use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use nib_syntax::{Style, StyleSpan};
use regex::{Regex as FastRegex, RegexBuilder as FastRegexBuilder};

use crate::settings::data_directory;

const FORMAT_VERSION: u32 = 1;
const MAX_RULES: usize = 512;
const MAX_PATTERNS_PER_RULE: usize = 256;
const MAX_PATTERN_BYTES: usize = 4096;

const STARTER_DOCUMENT: &str = r##"# Nib keyword highlighting rules.
#
# Each [[rules]] entry can target files by extension and is matched line by line.
# Custom styles override the built-in tree-sitter / UDL colors.
# highlight, warning and danger draw terminal-style background alerts.
#
# style: highlight, warning, danger, custom, comment, keyword, string, number, type, function, property, constant
# custom styles also accept foreground = "#RRGGBB" and background = "#RRGGBB"
# extensions: [] means every file; otherwise use values such as ["rs", "js"]
# regex: false matches literal text; true uses Rust regex
# Lookbehind and backreferences fall back to fancy-regex automatically.
# flags: optional i/m/s (case-insensitive, multiline, dotall)
#
# Example:
# [[rules]]
# name = "Errors"
# keywords = ["ERROR", "FATAL"]
# style = "danger"
# case_sensitive = true
# whole_word = true
# extensions = []

version = 1
enabled = true

[[rules]]
name = "TODO markers"
keywords = ["TODO", "FIXME", "HACK"]
style = "warning"
case_sensitive = true
whole_word = true
extensions = []
"##;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MatchMode {
    Literal,
    Regex,
}

#[derive(Clone, Debug)]
enum Matcher {
    Literal(String),
    Regex(FastRegex),
    Fancy(FancyRegex),
}

#[derive(Clone, Debug)]
struct RuleConfig {
    name: String,
    patterns: Vec<String>,
    mode: MatchMode,
    style: Style,
    case_sensitive: bool,
    multi_line: bool,
    dot_matches_new_line: bool,
    whole_word: bool,
    extensions: Vec<String>,
    enabled: bool,
}

#[derive(Clone, Debug)]
struct CompiledRule {
    config: RuleConfig,
    matchers: Vec<Matcher>,
}

impl CompiledRule {
    fn matches_extension(&self, extension: Option<&str>) -> bool {
        if !self.config.enabled {
            return false;
        }
        if self.config.extensions.is_empty() {
            return true;
        }
        extension.is_some_and(|extension| {
            self.config
                .extensions
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(extension))
        })
    }

    fn spans_for_line(&self, line: &str) -> Vec<StyleSpan> {
        let mut matches = Vec::new();
        for matcher in &self.matchers {
            match matcher {
                Matcher::Literal(pattern) => {
                    for (start, found) in line.match_indices(pattern) {
                        let end = start + found.len();
                        if self.config.whole_word && !is_whole_word(line, start, end) {
                            continue;
                        }
                        matches.push((start, end));
                    }
                }
                Matcher::Regex(regex) => {
                    for found in regex.find_iter(line) {
                        if found.start() == found.end() {
                            continue;
                        }
                        if self.config.whole_word
                            && !is_whole_word(line, found.start(), found.end())
                        {
                            continue;
                        }
                        matches.push((found.start(), found.end()));
                    }
                }
                Matcher::Fancy(regex) => {
                    for found in regex.find_iter(line) {
                        let Ok(found) = found else {
                            break;
                        };
                        if found.start() == found.end() {
                            continue;
                        }
                        if self.config.whole_word
                            && !is_whole_word(line, found.start(), found.end())
                        {
                            continue;
                        }
                        matches.push((found.start(), found.end()));
                    }
                }
            }
        }
        if matches.is_empty() {
            return Vec::new();
        }
        matches.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| right.1.cmp(&left.1)));
        matches.dedup();

        let mut spans: Vec<StyleSpan> = Vec::with_capacity(matches.len());
        let mut byte_cursor = 0usize;
        let mut char_cursor = 0usize;
        for (start_byte, end_byte) in matches {
            if start_byte > byte_cursor {
                char_cursor += line[byte_cursor..start_byte].chars().count();
                byte_cursor = start_byte;
            }
            let start = char_cursor;
            if spans.last().is_some_and(|span| start < span.end) {
                continue;
            }
            let end = start + line[start_byte..end_byte].chars().count();
            if let Some(previous) = spans.last_mut() {
                if previous.end == start {
                    previous.end = end;
                    continue;
                }
            }
            spans.push(StyleSpan {
                start,
                end,
                style: self.config.style,
            });
        }
        spans
    }
}

/// User-defined keyword highlighting rules, loaded from the app data folder.
#[derive(Clone, Debug)]
pub struct KeywordRules {
    enabled: bool,
    rules: Vec<CompiledRule>,
    error: Option<String>,
}

impl Default for KeywordRules {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: Vec::new(),
            error: None,
        }
    }
}

impl KeywordRules {
    pub fn load() -> Self {
        let mut rules = Self::default();
        let _ = rules.reload();
        rules
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_active(&self) -> bool {
        self.enabled && !self.rules.is_empty()
    }

    pub fn summary(&self) -> String {
        if let Some(error) = &self.error {
            let first = error.lines().next().unwrap_or(error);
            return format!("规则加载失败 · {first}");
        }
        if self.rules.is_empty() {
            return "尚无自定义规则".to_string();
        }
        format!(
            "{} 条规则 · {}",
            self.rules.len(),
            if self.enabled {
                "已启用"
            } else {
                "已停用"
            }
        )
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let Some(path) = rules_path() else {
            let error = "无法确定规则存储目录".to_string();
            self.error = Some(error.clone());
            return Err(error);
        };
        if !path.is_file() {
            self.enabled = true;
            self.rules.clear();
            self.error = None;
            return Ok(());
        }
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
        match parse_document(&text).and_then(|document| {
            compile_rules(document.rules).map(|rules| (document.enabled, rules))
        }) {
            Ok((enabled, rules)) => {
                self.enabled = enabled;
                self.rules = rules;
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    pub fn import_from(&mut self, path: &Path) -> Result<usize, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let is_json = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            || text.trim_start().starts_with('{');
        let document = if is_json {
            parse_portix_document(text)?
        } else {
            parse_document(text)?
        };
        let imported = compile_rules(document.rules)?;
        let imported_count = imported.len();
        if imported_count == 0 {
            return Err("导入文件中没有规则".to_string());
        }
        let mut names: HashSet<String> = self
            .rules
            .iter()
            .map(|rule| rule.config.name.to_ascii_lowercase())
            .collect();
        let new_count = imported
            .iter()
            .filter(|rule| names.insert(rule.config.name.to_ascii_lowercase()))
            .count();
        if self.rules.len().saturating_add(new_count) > MAX_RULES {
            return Err(format!("规则总数不能超过 {MAX_RULES} 条"));
        }
        for rule in imported {
            if let Some(existing) = self
                .rules
                .iter_mut()
                .find(|existing| existing.config.name.eq_ignore_ascii_case(&rule.config.name))
            {
                *existing = rule;
            } else {
                self.rules.push(rule);
            }
        }
        self.error = None;
        Ok(imported_count)
    }

    pub fn save(&self) -> Result<(), String> {
        let path = rules_path().ok_or_else(|| "无法确定规则存储目录".to_string())?;
        self.write_to(&path)
    }

    pub fn export_to(&self, path: &Path) -> Result<(), String> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase());
        let text = match extension.as_deref() {
            None | Some("toml") => self.serialize(),
            Some("json") => self.serialize_portix()?,
            Some(other) => {
                return Err(format!(
                    "不支持的导出格式: .{other}（仅支持 .toml 或 .json）"
                ))
            }
        };
        self.write_text(path, &text)
    }

    pub fn spans_for_line(&self, line: &str, extension: Option<&str>) -> Vec<StyleSpan> {
        if !self.enabled {
            return Vec::new();
        }
        let mut spans = Vec::new();
        for rule in &self.rules {
            if !rule.matches_extension(extension) {
                continue;
            }
            let rule_spans = rule.spans_for_line(line);
            if !rule_spans.is_empty() {
                spans = overlay_spans(&spans, &rule_spans);
            }
        }
        spans
    }

    fn write_to(&self, path: &Path) -> Result<(), String> {
        self.write_text(path, &self.serialize())
    }

    fn write_text(&self, path: &Path, text: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建规则目录失败: {error}"))?;
        }
        fs::write(path, text).map_err(|error| format!("写入规则失败: {error}"))
    }

    fn serialize(&self) -> String {
        let mut text = String::from(
            "# Nib keyword highlighting rules.\n\
             # Edit this file, then use Settings > Keyword Highlighting > Reload.\n\
             # style: highlight, warning, danger, custom, comment, keyword, string, number, type, function, property, constant\n\n",
        );
        text.push_str(&format!("version = {FORMAT_VERSION}\n"));
        text.push_str(&format!("enabled = {}\n\n", self.enabled));
        for rule in &self.rules {
            text.push_str("[[rules]]\n");
            text.push_str(&format!("name = {}\n", toml_string(&rule.config.name)));
            let key = if rule.config.mode == MatchMode::Regex {
                "patterns"
            } else {
                "keywords"
            };
            text.push_str(&format!(
                "{key} = [{}]\n",
                rule.config
                    .patterns
                    .iter()
                    .map(|pattern| toml_string(pattern))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            if rule.config.mode == MatchMode::Regex {
                text.push_str("regex = true\n");
            }
            text.push_str(&format!("style = \"{}\"\n", style_name(rule.config.style)));
            if let Style::Custom {
                foreground,
                background,
            } = rule.config.style
            {
                if let Some(foreground) = foreground {
                    text.push_str(&format!("foreground = \"{}\"\n", color_hex(foreground)));
                }
                if let Some(background) = background {
                    text.push_str(&format!("background = \"{}\"\n", color_hex(background)));
                }
            }
            text.push_str(&format!(
                "case_sensitive = {}\n",
                rule.config.case_sensitive
            ));
            let mut flags = String::new();
            if rule.config.multi_line {
                flags.push('m');
            }
            if rule.config.dot_matches_new_line {
                flags.push('s');
            }
            if !flags.is_empty() {
                text.push_str(&format!("flags = \"{flags}\"\n"));
            }
            text.push_str(&format!("whole_word = {}\n", rule.config.whole_word));
            text.push_str(&format!(
                "extensions = [{}]\n",
                rule.config
                    .extensions
                    .iter()
                    .map(|extension| toml_string(extension))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            if !rule.config.enabled {
                text.push_str("enabled = false\n");
            }
            text.push('\n');
        }
        text
    }

    fn serialize_portix(&self) -> Result<String, String> {
        let rules = self
            .rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let mut object = serde_json::Map::new();
                object.insert(
                    "id".to_string(),
                    serde_json::Value::String(format!("nib-rule-{}", index + 1)),
                );
                object.insert(
                    "name".to_string(),
                    serde_json::Value::String(rule.config.name.clone()),
                );
                object.insert(
                    "pattern".to_string(),
                    serde_json::Value::String(portix_pattern(&rule.config)),
                );
                object.insert(
                    "flags".to_string(),
                    serde_json::Value::String(portix_flags(&rule.config)),
                );
                object.insert(
                    "enabled".to_string(),
                    serde_json::Value::Bool(rule.config.enabled),
                );
                let (foreground, background) = portix_colors(rule.config.style);
                if let Some(foreground) = foreground {
                    object.insert(
                        "foreground".to_string(),
                        serde_json::Value::String(color_hex(foreground)),
                    );
                }
                if let Some(background) = background {
                    object.insert(
                        "background".to_string(),
                        serde_json::Value::String(color_hex(background)),
                    );
                }
                serde_json::Value::Object(object)
            })
            .collect::<Vec<_>>();
        let document = serde_json::json!({
            "version": FORMAT_VERSION,
            "exportedAt": SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0),
            "rules": rules,
        });
        serde_json::to_string_pretty(&document)
            .map_err(|error| format!("序列化 Portix JSON 失败: {error}"))
    }
}

fn portix_pattern(config: &RuleConfig) -> String {
    let mut alternatives = config
        .patterns
        .iter()
        .map(|pattern| match config.mode {
            MatchMode::Literal => regex::escape(pattern),
            MatchMode::Regex => pattern.clone(),
        })
        .collect::<Vec<_>>();
    let joined = if alternatives.len() == 1 {
        alternatives.pop().unwrap_or_default()
    } else {
        alternatives
            .into_iter()
            .map(|alternative| format!("(?:{alternative})"))
            .collect::<Vec<_>>()
            .join("|")
    };
    if config.whole_word {
        format!("(?<!\\w)(?:{joined})(?!\\w)")
    } else {
        joined
    }
}

fn portix_flags(config: &RuleConfig) -> String {
    let mut flags = String::new();
    if !config.case_sensitive {
        flags.push('i');
    }
    if config.multi_line {
        flags.push('m');
    }
    if config.dot_matches_new_line {
        flags.push('s');
    }
    flags
}

fn portix_colors(style: Style) -> (Option<u32>, Option<u32>) {
    match style {
        Style::Highlight => (Some(0xFF9B_E8B0), Some(0xFF12_3322)),
        Style::Warning => (Some(0xFFFF_D88A), Some(0xFF40_320F)),
        Style::Danger => (Some(0xFFFF_7070), Some(0xFF5A_1010)),
        Style::Custom {
            foreground,
            background,
        } => (foreground, background),
        _ => (None, None),
    }
}

pub fn rules_path() -> Option<PathBuf> {
    data_directory().map(|directory| directory.join("keyword-highlights.toml"))
}

pub fn ensure_rules_file() -> Result<PathBuf, String> {
    let path = rules_path().ok_or_else(|| "无法确定规则存储目录".to_string())?;
    if path.is_file() {
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建规则目录失败: {error}"))?;
    }
    fs::write(&path, STARTER_DOCUMENT).map_err(|error| format!("创建规则文件失败: {error}"))?;
    Ok(path)
}

/// Overlay custom spans on top of built-in syntax spans. Overrides win.
pub fn overlay_spans(base: &[StyleSpan], overrides: &[StyleSpan]) -> Vec<StyleSpan> {
    if overrides.is_empty() {
        return base.to_vec();
    }
    let mut result = base.to_vec();
    for override_span in overrides {
        if override_span.start >= override_span.end {
            continue;
        }
        let mut next = Vec::with_capacity(result.len() + 2);
        for span in &result {
            if span.end <= override_span.start || span.start >= override_span.end {
                next.push(*span);
                continue;
            }
            if span.start < override_span.start {
                next.push(StyleSpan {
                    start: span.start,
                    end: override_span.start,
                    style: span.style,
                });
            }
            if span.end > override_span.end {
                next.push(StyleSpan {
                    start: override_span.end,
                    end: span.end,
                    style: span.style,
                });
            }
        }
        next.push(*override_span);
        result = next;
    }
    normalize_spans(result)
}

fn normalize_spans(mut spans: Vec<StyleSpan>) -> Vec<StyleSpan> {
    spans.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| right.end.cmp(&left.end))
            .then_with(|| style_rank(left.style).cmp(&style_rank(right.style)))
    });
    let mut output: Vec<StyleSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.start >= span.end {
            continue;
        }
        if let Some(previous) = output.last_mut() {
            if span.start < previous.end {
                if previous.style == span.style {
                    previous.end = previous.end.max(span.end);
                }
                continue;
            }
            if previous.end == span.start && previous.style == span.style {
                previous.end = span.end;
                continue;
            }
        }
        output.push(span);
    }
    output
}

fn style_rank(style: Style) -> u8 {
    match style {
        Style::Plain => 0,
        Style::Comment => 1,
        Style::Keyword => 2,
        Style::String => 3,
        Style::Number => 4,
        Style::Type => 5,
        Style::Function => 6,
        Style::Property => 7,
        Style::Constant => 8,
        Style::Highlight => 9,
        Style::Warning => 10,
        Style::Danger => 11,
        Style::Custom { .. } => 12,
    }
}

fn is_whole_word(line: &str, start: usize, end: usize) -> bool {
    let before = line[..start].chars().next_back();
    let after = line[end..].chars().next();
    !before.is_some_and(is_word_character) && !after.is_some_and(is_word_character)
}

fn is_word_character(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

struct RuleDraft {
    name: Option<String>,
    patterns: Vec<String>,
    mode: MatchMode,
    style: Style,
    foreground: Option<u32>,
    background: Option<u32>,
    case_sensitive: Option<bool>,
    multi_line: Option<bool>,
    dot_matches_new_line: Option<bool>,
    whole_word: Option<bool>,
    extensions: Vec<String>,
    enabled: bool,
}

impl Default for RuleDraft {
    fn default() -> Self {
        Self {
            name: None,
            patterns: Vec::new(),
            mode: MatchMode::Literal,
            style: Style::Keyword,
            foreground: None,
            background: None,
            case_sensitive: None,
            multi_line: None,
            dot_matches_new_line: None,
            whole_word: None,
            extensions: Vec::new(),
            enabled: true,
        }
    }
}

impl RuleDraft {
    fn new() -> Self {
        Self::default()
    }
}

struct ParsedDocument {
    enabled: bool,
    rules: Vec<RuleDraft>,
}

fn parse_document(text: &str) -> Result<ParsedDocument, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut enabled = true;
    let mut rules = Vec::new();
    let mut current: Option<RuleDraft> = None;
    let mut pending: Option<(String, String)> = None;

    for (line_number, raw) in text.lines().enumerate() {
        let trimmed = strip_comment(raw).trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((key, mut value)) = pending.take() {
            if trimmed.starts_with("[[") {
                return Err(format!(
                    "第 {} 行: 数组尚未闭合",
                    line_number.saturating_sub(1)
                ));
            }
            value.push(' ');
            value.push_str(trimmed);
            if bracket_balance(&value) > 0 {
                pending = Some((key, value));
            } else {
                apply_value(&mut enabled, current.as_mut(), &key, &value)
                    .map_err(|error| format!("第 {} 行: {error}", line_number + 1))?;
            }
            continue;
        }
        if trimmed == "[[rules]]" || trimmed == "[[rule]]" {
            finish_rule(&mut current, &mut rules)?;
            current = Some(RuleDraft::new());
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if value.starts_with('[') && bracket_balance(value) > 0 {
            pending = Some((key, value.to_string()));
        } else {
            apply_value(&mut enabled, current.as_mut(), &key, value)
                .map_err(|error| format!("第 {} 行: {error}", line_number + 1))?;
        }
    }
    if let Some((key, _)) = pending {
        return Err(format!("{key} 数组未闭合"));
    }
    finish_rule(&mut current, &mut rules)?;
    Ok(ParsedDocument { enabled, rules })
}

fn parse_portix_document(text: &str) -> Result<ParsedDocument, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Portix JSON 解析失败: {error}"))?;
    let rules = value
        .get("rules")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Portix JSON 缺少 rules 数组".to_string())?;
    let mut drafts = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        let object = rule
            .as_object()
            .ok_or_else(|| format!("第 {} 条规则不是对象", index + 1))?;
        let id = object
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let name = object
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .or((!id.is_empty()).then_some(id))
            .ok_or_else(|| format!("第 {} 条规则缺少 name/id", index + 1))?;
        let pattern = object
            .get("pattern")
            .and_then(serde_json::Value::as_str)
            .filter(|pattern| !pattern.trim().is_empty())
            .ok_or_else(|| format!("规则“{name}”缺少 pattern"))?;
        let flags = object
            .get("flags")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let foreground = object
            .get("foreground")
            .and_then(serde_json::Value::as_str)
            .map(parse_color)
            .transpose()
            .map_err(|error| format!("规则“{name}”{error}"))?;
        let background = object
            .get("background")
            .and_then(serde_json::Value::as_str)
            .map(parse_color)
            .transpose()
            .map_err(|error| format!("规则“{name}”{error}"))?;
        let mut draft = RuleDraft {
            name: Some(name.to_string()),
            patterns: vec![pattern.to_string()],
            mode: MatchMode::Regex,
            style: Style::Highlight,
            foreground,
            background,
            case_sensitive: None,
            multi_line: None,
            dot_matches_new_line: None,
            whole_word: Some(false),
            extensions: Vec::new(),
            enabled: object
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        };
        apply_flags(&mut draft, flags).map_err(|error| format!("规则“{name}”{error}"))?;
        drafts.push(draft);
    }
    Ok(ParsedDocument {
        enabled: true,
        rules: drafts,
    })
}

fn finish_rule(current: &mut Option<RuleDraft>, rules: &mut Vec<RuleDraft>) -> Result<(), String> {
    let Some(rule) = current.take() else {
        return Ok(());
    };
    let name = rule
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "[[rules]] 缺少 name".to_string())?;
    if rule.patterns.is_empty() {
        return Err(format!("规则“{name}”缺少 keywords 或 patterns"));
    }
    rules.push(rule);
    Ok(())
}

fn apply_value(
    enabled: &mut bool,
    current: Option<&mut RuleDraft>,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let Some(rule) = current else {
        match key {
            "enabled" => *enabled = parse_bool(value)?,
            "version" => {
                let version = value
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| "version 必须是数字".to_string())?;
                if version > FORMAT_VERSION {
                    return Err(format!(
                        "规则文件版本 {version} 高于当前支持的 {FORMAT_VERSION}"
                    ));
                }
            }
            _ => {}
        }
        return Ok(());
    };
    match key {
        "name" => rule.name = Some(parse_string(value)?),
        "keywords" | "patterns" => {
            rule.patterns = parse_string_array(value);
        }
        "style" => {
            let value = unquote(value)?;
            rule.style = parse_style(&value).ok_or_else(|| format!("不支持的 style: {value}"))?;
        }
        "foreground" | "fg" => rule.foreground = Some(parse_color(value)?),
        "background" | "bg" => rule.background = Some(parse_color(value)?),
        "flags" => apply_flags(rule, &unquote(value)?)?,
        "case_sensitive" => rule.case_sensitive = Some(parse_bool(value)?),
        "multiline" | "multi_line" => rule.multi_line = Some(parse_bool(value)?),
        "dotall" | "dot_matches_new_line" => rule.dot_matches_new_line = Some(parse_bool(value)?),
        "whole_word" => rule.whole_word = Some(parse_bool(value)?),
        "extensions" => {
            rule.extensions = parse_string_array(value)
                .into_iter()
                .map(|extension| {
                    extension
                        .trim()
                        .trim_start_matches('.')
                        .to_ascii_lowercase()
                })
                .filter(|extension| !extension.is_empty() && extension != "*")
                .collect();
        }
        "regex" => {
            rule.mode = if parse_bool(value)? {
                MatchMode::Regex
            } else {
                MatchMode::Literal
            };
        }
        "mode" | "match" => {
            let value = unquote(value)?;
            rule.mode = match value.trim().to_ascii_lowercase().as_str() {
                "regex" | "regexp" => MatchMode::Regex,
                "literal" | "text" | "keyword" => MatchMode::Literal,
                _ => return Err(format!("不支持的 mode: {value}")),
            };
        }
        "enabled" => rule.enabled = parse_bool(value)?,
        _ => {}
    }
    Ok(())
}

fn compile_rules(drafts: Vec<RuleDraft>) -> Result<Vec<CompiledRule>, String> {
    if drafts.len() > MAX_RULES {
        return Err(format!("规则总数不能超过 {MAX_RULES} 条"));
    }
    let mut rules = Vec::with_capacity(drafts.len());
    let mut names = HashSet::new();
    for draft in drafts {
        let name = draft
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "规则缺少 name".to_string())?
            .to_string();
        let mut patterns = draft
            .patterns
            .into_iter()
            .map(|pattern| pattern.trim().to_string())
            .filter(|pattern| !pattern.is_empty())
            .collect::<Vec<_>>();
        patterns.dedup();
        if patterns.is_empty() {
            return Err(format!("规则“{name}”没有有效匹配项"));
        }
        if patterns.len() > MAX_PATTERNS_PER_RULE {
            return Err(format!(
                "规则“{name}”最多支持 {MAX_PATTERNS_PER_RULE} 个匹配项"
            ));
        }
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(format!("规则名称重复: {name}"));
        }
        let case_sensitive = draft.case_sensitive.unwrap_or(true);
        let multi_line = draft.multi_line.unwrap_or(false);
        let dot_matches_new_line = draft.dot_matches_new_line.unwrap_or(false);
        let whole_word = draft.whole_word.unwrap_or(true);
        let style = if draft.foreground.is_some() || draft.background.is_some() {
            Style::Custom {
                foreground: draft.foreground,
                background: draft.background,
            }
        } else {
            draft.style
        };
        let mut matchers = Vec::with_capacity(patterns.len());
        for pattern in &patterns {
            if pattern.len() > MAX_PATTERN_BYTES {
                return Err(format!("规则“{name}”的匹配项过长"));
            }
            matchers.push(match draft.mode {
                MatchMode::Literal if case_sensitive => Matcher::Literal(pattern.clone()),
                MatchMode::Literal => Matcher::Regex(build_fast_regex(
                    &regex::escape(pattern),
                    true,
                    false,
                    false,
                )?),
                MatchMode::Regex => {
                    build_matcher(pattern, !case_sensitive, multi_line, dot_matches_new_line)?
                }
            });
        }
        rules.push(CompiledRule {
            config: RuleConfig {
                name,
                patterns,
                mode: draft.mode,
                style,
                case_sensitive,
                multi_line,
                dot_matches_new_line,
                whole_word,
                extensions: draft.extensions,
                enabled: draft.enabled,
            },
            matchers,
        });
    }
    Ok(rules)
}

fn build_matcher(
    pattern: &str,
    case_insensitive: bool,
    multi_line: bool,
    dot_matches_new_line: bool,
) -> Result<Matcher, String> {
    match build_fast_regex(pattern, case_insensitive, multi_line, dot_matches_new_line) {
        Ok(regex) => Ok(Matcher::Regex(regex)),
        Err(fast_error) => {
            build_fancy_regex(pattern, case_insensitive, multi_line, dot_matches_new_line)
                .map(Matcher::Fancy)
                .map_err(|fancy_error| {
                    format!("正则表达式无效: {fancy_error}\nRust regex 回退原因: {fast_error}")
                })
        }
    }
}

fn build_fast_regex(
    pattern: &str,
    case_insensitive: bool,
    multi_line: bool,
    dot_matches_new_line: bool,
) -> Result<FastRegex, String> {
    FastRegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .multi_line(multi_line)
        .dot_matches_new_line(dot_matches_new_line)
        .unicode(true)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|error| format!("正则表达式无效: {error}"))
}

fn build_fancy_regex(
    pattern: &str,
    case_insensitive: bool,
    multi_line: bool,
    dot_matches_new_line: bool,
) -> Result<FancyRegex, String> {
    FancyRegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .multi_line(multi_line)
        .dot_matches_new_line(dot_matches_new_line)
        .backtrack_limit(1_000_000)
        .delegate_size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|error| format!("正则表达式无效: {error}"))
}

fn parse_bool(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("布尔值无效: {value}")),
    }
}

fn apply_flags(rule: &mut RuleDraft, flags: &str) -> Result<(), String> {
    for flag in flags.chars().map(|flag| flag.to_ascii_lowercase()) {
        match flag {
            'i' => rule.case_sensitive = Some(false),
            'm' => rule.multi_line = Some(true),
            's' => rule.dot_matches_new_line = Some(true),
            'g' | 'u' | 'v' | 'y' | 'd' => {}
            other => return Err(format!("不支持的 flags: {other}")),
        }
    }
    Ok(())
}

fn parse_style(value: &str) -> Option<Style> {
    Some(match value.trim().to_ascii_lowercase().as_str() {
        "highlight" | "terminal" | "mark" | "终端" | "高亮" => Style::Highlight,
        "warning" | "warn" | "警告" => Style::Warning,
        "danger" | "error" | "alert" | "错误" | "告警" => Style::Danger,
        "custom" | "自定义" => Style::Highlight,
        "comment" | "注释" => Style::Comment,
        "keyword" | "关键字" => Style::Keyword,
        "string" | "字符串" => Style::String,
        "number" | "数字" => Style::Number,
        "type" | "类型" => Style::Type,
        "function" | "函数" => Style::Function,
        "property" | "属性" => Style::Property,
        "constant" | "常量" => Style::Constant,
        "plain" | "text" | "普通" => Style::Plain,
        _ => return None,
    })
}

fn style_name(style: Style) -> &'static str {
    match style {
        Style::Highlight => "highlight",
        Style::Warning => "warning",
        Style::Danger => "danger",
        Style::Custom { .. } => "custom",
        Style::Plain => "plain",
        Style::Comment => "comment",
        Style::Keyword => "keyword",
        Style::String => "string",
        Style::Number => "number",
        Style::Type => "type",
        Style::Function => "function",
        Style::Property => "property",
        Style::Constant => "constant",
    }
}

fn color_hex(value: u32) -> String {
    if value >> 24 == 0xFF {
        format!("#{:06X}", value & 0x00FF_FFFF)
    } else {
        format!("#{value:08X}")
    }
}

fn parse_color(value: &str) -> Result<u32, String> {
    let value = unquote(value)?;
    let hex = value.trim().trim_start_matches('#');
    let parsed = match hex.len() {
        6 => u32::from_str_radix(hex, 16).map(|rgb| 0xFF00_0000 | rgb),
        8 => u32::from_str_radix(hex, 16),
        _ => return Err(format!("颜色格式无效: {value}")),
    };
    parsed.map_err(|_| format!("颜色格式无效: {value}"))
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

fn parse_string(value: &str) -> Result<String, String> {
    let value = value.trim();
    let quote = value
        .chars()
        .next()
        .ok_or_else(|| "缺少字符串".to_string())?;
    if !matches!(quote, '"' | '\'') {
        return Err(format!("字符串必须使用引号: {value}"));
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
            return Ok(output);
        }
        output.push(character);
    }
    Err("字符串未闭合".to_string())
}

fn unquote(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if matches!(trimmed.chars().next(), Some('"' | '\'')) {
        parse_string(trimmed)
    } else {
        Ok(trimmed.to_string())
    }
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

fn toml_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            _ => output.push(character),
        }
    }
    output.push('"');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(text: &str) -> KeywordRules {
        let document = parse_document(text).unwrap();
        KeywordRules {
            enabled: document.enabled,
            rules: compile_rules(document.rules).unwrap(),
            error: None,
        }
    }

    fn temp_path(extension: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("nib-keyword-{unique}.{extension}"))
    }

    fn rules_with_count(count: usize) -> KeywordRules {
        let mut text = String::from("version = 1\nenabled = true\n");
        for index in 0..count {
            text.push_str(&format!(
                "\n[[rules]]\nname = \"Rule {index}\"\nkeywords = [\"needle{index}\"]\n"
            ));
        }
        rules(&text)
    }

    #[test]
    fn parses_literal_regex_and_scoped_rules() {
        let rules = rules(
            r#"
version = 1
enabled = true

[[rules]]
name = "TODO"
keywords = ["TODO", "FIXME"]
style = "constant"
case_sensitive = false
whole_word = true

[[rules]]
name = "Issue"
patterns = ["BUG-\\d+"]
regex = true
style = "number"
extensions = [".rs", "MD"]
"#,
        );
        assert_eq!(rules.rule_count(), 2);
        assert_eq!(
            rules.spans_for_line("todo BUG-42 FIXME", Some("rs")),
            vec![
                StyleSpan {
                    start: 0,
                    end: 4,
                    style: Style::Constant,
                },
                StyleSpan {
                    start: 5,
                    end: 11,
                    style: Style::Number,
                },
                StyleSpan {
                    start: 12,
                    end: 17,
                    style: Style::Constant,
                },
            ]
        );
        assert!(rules.spans_for_line("BUG-42", Some("txt")).is_empty());
        assert_eq!(
            rules.spans_for_line("BUG-42", Some("md")),
            vec![StyleSpan {
                start: 0,
                end: 6,
                style: Style::Number,
            }]
        );
    }

    #[test]
    fn whole_word_respects_unicode_identifiers() {
        let rules = rules(
            r#"
[[rules]]
name = "Word"
keywords = ["name"]
whole_word = true
"#,
        );
        assert_eq!(
            rules
                .spans_for_line("name name_ 中文name name中文", None)
                .iter()
                .map(|span| span.start)
                .collect::<Vec<_>>(),
            vec![0]
        );
        assert_eq!(
            rules
                .spans_for_line("名字 name", None)
                .iter()
                .map(|span| span.start)
                .collect::<Vec<_>>(),
            vec![3]
        );
    }

    #[test]
    fn parses_terminal_alert_styles() {
        let rules = rules(
            r#"
[[rules]]
name = "Errors"
keywords = ["ERROR"]
style = "danger"

[[rules]]
name = "Warnings"
keywords = ["WARN"]
style = "terminal"

[[rules]]
name = "Alerts"
keywords = ["ALERT"]
style = "warning"
"#,
        );
        assert_eq!(
            rules
                .spans_for_line("ERROR WARN ALERT", None)
                .into_iter()
                .map(|span| span.style)
                .collect::<Vec<_>>(),
            vec![Style::Danger, Style::Highlight, Style::Warning]
        );
        let serialized = rules.serialize();
        assert!(serialized.contains("style = \"danger\""));
        assert!(serialized.contains("style = \"highlight\""));
        assert!(serialized.contains("style = \"warning\""));
    }

    #[test]
    fn imports_portix_json_with_custom_colors() {
        let document = parse_portix_document(
            r##"{
                "version": 1,
                "rules": [
                    {
                        "id": "robot-fatal",
                        "name": "Fatal",
                        "pattern": "\\[F\\]:|panic",
                        "flags": "i",
                        "enabled": true,
                        "background": "#5a1010",
                        "foreground": "#ff7070"
                    }
                ]
            }"##,
        )
        .unwrap();
        let imported = KeywordRules {
            enabled: true,
            rules: compile_rules(document.rules).unwrap(),
            error: None,
        };
        assert_eq!(
            imported.spans_for_line("[F]: PANIC", None),
            vec![
                StyleSpan {
                    start: 0,
                    end: 4,
                    style: Style::Custom {
                        foreground: Some(0xFFFF_7070),
                        background: Some(0xFF5A_1010),
                    },
                },
                StyleSpan {
                    start: 5,
                    end: 10,
                    style: Style::Custom {
                        foreground: Some(0xFFFF_7070),
                        background: Some(0xFF5A_1010),
                    },
                },
            ]
        );
        let serialized = imported.serialize();
        assert!(serialized.contains("style = \"custom\""));
        assert!(serialized.contains("foreground = \"#FF7070\""));
        assert!(serialized.contains("background = \"#5A1010\""));
        let reparsed = rules(&serialized);
        assert_eq!(
            reparsed.spans_for_line("panic", None)[0].style,
            Style::Custom {
                foreground: Some(0xFFFF_7070),
                background: Some(0xFF5A_1010),
            }
        );
    }

    #[test]
    fn overlays_custom_style_on_builtin_spans() {
        let base = vec![
            StyleSpan {
                start: 0,
                end: 4,
                style: Style::Comment,
            },
            StyleSpan {
                start: 5,
                end: 12,
                style: Style::String,
            },
        ];
        let overrides = vec![StyleSpan {
            start: 2,
            end: 8,
            style: Style::Constant,
        }];
        assert_eq!(
            overlay_spans(&base, &overrides),
            vec![
                StyleSpan {
                    start: 0,
                    end: 2,
                    style: Style::Comment,
                },
                StyleSpan {
                    start: 2,
                    end: 8,
                    style: Style::Constant,
                },
                StyleSpan {
                    start: 8,
                    end: 12,
                    style: Style::String,
                },
            ]
        );
    }

    #[test]
    fn serializes_to_importable_toml() {
        let parsed_rules = rules(
            r#"
[[rules]]
name = "Quoted"
patterns = ["a\"b", "BUG-\\d+"]
regex = true
style = "type"
whole_word = false
extensions = ["rs"]
"#,
        );
        let serialized = parsed_rules.serialize();
        let parsed = rules(&serialized);
        assert_eq!(parsed.rule_count(), 1);
        assert_eq!(
            parsed.spans_for_line("a\"b BUG-7", Some("rs")),
            vec![
                StyleSpan {
                    start: 0,
                    end: 3,
                    style: Style::Type,
                },
                StyleSpan {
                    start: 4,
                    end: 9,
                    style: Style::Type,
                },
            ]
        );
    }

    #[test]
    fn rejects_invalid_regex_and_duplicate_names() {
        let invalid = parse_document(
            r#"
[[rules]]
name = "Broken"
patterns = ["("]
regex = true
"#,
        )
        .unwrap();
        assert!(compile_rules(invalid.rules).is_err());

        let duplicate = parse_document(
            r#"
[[rules]]
name = "Same"
keywords = ["a"]

[[rules]]
name = "same"
keywords = ["b"]
"#,
        )
        .unwrap();
        assert!(compile_rules(duplicate.rules).is_err());
    }

    #[test]
    fn import_replaces_existing_rules_at_capacity() {
        let mut current = rules_with_count(MAX_RULES);
        let path = temp_path("toml");
        fs::write(
            &path,
            "[[rules]]\nname = \"rule 0\"\nkeywords = [\"replaced\"]\n",
        )
        .unwrap();
        let result = current.import_from(&path);
        let _ = fs::remove_file(&path);

        assert_eq!(result.unwrap(), 1);
        assert_eq!(current.rule_count(), MAX_RULES);
        assert_eq!(
            current.spans_for_line("replaced", None),
            vec![StyleSpan {
                start: 0,
                end: 8,
                style: Style::Keyword,
            }]
        );
    }

    #[test]
    fn import_rejects_new_rules_at_capacity() {
        let mut current = rules_with_count(MAX_RULES);
        let path = temp_path("toml");
        fs::write(
            &path,
            "[[rules]]\nname = \"Overflow\"\nkeywords = [\"overflow\"]\n",
        )
        .unwrap();
        let result = current.import_from(&path);
        let _ = fs::remove_file(&path);

        assert!(result.is_err());
        assert_eq!(current.rule_count(), MAX_RULES);
    }

    #[test]
    fn exports_toml_and_portix_json() {
        let current = rules(
            r#"
[[rules]]
name = "TODO"
keywords = ["TODO"]
style = "warning"

[[rules]]
name = "Fatal"
patterns = ["\\[F\\]:|panic"]
regex = true
style = "danger"
case_sensitive = false
whole_word = false
"#,
        );

        let toml_path = temp_path("toml");
        current.export_to(&toml_path).unwrap();
        let toml = fs::read_to_string(&toml_path).unwrap();
        let _ = fs::remove_file(&toml_path);
        assert!(toml.contains("[[rules]]"));
        assert!(toml.contains("name = \"TODO\""));

        let json_path = temp_path("json");
        current.export_to(&json_path).unwrap();
        let json = fs::read_to_string(&json_path).unwrap();
        let _ = fs::remove_file(&json_path);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let exported = value["rules"].as_array().unwrap();
        assert_eq!(exported.len(), 2);
        assert_eq!(exported[0]["name"], "TODO");
        assert_eq!(exported[0]["pattern"], "(?<!\\w)(?:TODO)(?!\\w)");
        assert_eq!(exported[0]["background"], "#40320F");
        assert_eq!(exported[1]["flags"], "i");
        assert_eq!(exported[1]["background"], "#5A1010");

        let imported = KeywordRules {
            enabled: true,
            rules: compile_rules(parse_portix_document(&json).unwrap().rules).unwrap(),
            error: None,
        };
        assert_eq!(imported.rule_count(), 2);
        assert!(!imported.spans_for_line("TODO", None).is_empty());
        assert!(!imported.spans_for_line("PANIC", None).is_empty());

        let unsupported = temp_path("yaml");
        assert!(current.export_to(&unsupported).is_err());
        assert!(!unsupported.exists());
    }

    #[test]
    fn supports_lookbehind_and_backreferences() {
        let current = rules(
            r#"
[[rules]]
name = "Behind"
patterns = ["(?<=id=)\\d+"]
regex = true
whole_word = false

[[rules]]
name = "Repeat"
patterns = ["\\b(\\w+)\\s+\\1\\b"]
regex = true
whole_word = false
"#,
        );
        assert_eq!(
            current.spans_for_line("id=42", None),
            vec![StyleSpan {
                start: 3,
                end: 5,
                style: Style::Keyword,
            }]
        );
        assert_eq!(
            current.spans_for_line("foo foo bar", None),
            vec![StyleSpan {
                start: 0,
                end: 7,
                style: Style::Keyword,
            }]
        );
    }

    #[test]
    fn applies_case_multiline_and_dotall_flags() {
        let current = rules(
            r#"
[[rules]]
name = "Flags"
patterns = ["ERROR boom"]
regex = true
flags = "ims"
whole_word = false
"#,
        );
        let config = &current.rules[0].config;
        assert!(!config.case_sensitive);
        assert!(config.multi_line);
        assert!(config.dot_matches_new_line);
        assert_eq!(
            current.spans_for_line("error boom", None),
            vec![StyleSpan {
                start: 0,
                end: 10,
                style: Style::Keyword,
            }]
        );
        assert!(current.serialize().contains("flags = \"ms\""));

        let document = parse_portix_document(
            r#"{"rules":[{"name":"Flags","pattern":"ERROR boom","flags":"gimsuy"}]}"#,
        )
        .unwrap();
        let imported = compile_rules(document.rules).unwrap();
        let config = &imported[0].config;
        assert!(!config.case_sensitive);
        assert!(config.multi_line);
        assert!(config.dot_matches_new_line);
    }

    #[test]
    fn imports_portix_json_with_bom() {
        let mut current = KeywordRules::default();
        let path = temp_path("json");
        fs::write(
            &path,
            "\u{feff}{\"version\":1,\"rules\":[{\"name\":\"Fatal\",\"pattern\":\"panic\",\"flags\":\"i\"}]}",
        )
        .unwrap();
        let result = current.import_from(&path);
        let _ = fs::remove_file(&path);

        assert_eq!(result.unwrap(), 1);
        assert_eq!(current.rule_count(), 1);
        assert!(!current.spans_for_line("PANIC", None).is_empty());
    }
}
