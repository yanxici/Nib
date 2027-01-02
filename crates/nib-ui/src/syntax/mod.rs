mod context;
mod folding;
mod highlighter;

use std::{collections::HashMap, rc::Rc, sync::LazyLock};

use gpui::{App, Global, SharedString};
use gpui_base::input::{
    AutoClosingPair, BracketPair, IndentationRules, InputHighlighterFactory, LanguageProvider,
    SyntaxContext, SyntaxContextProvider, language_config::LanguageConfig, set_language_provider,
};
use regex::Regex;
use syntect::parsing::{SyntaxReference, SyntaxSet};

#[cfg(test)]
pub(crate) use context::CommentStyle;
pub(crate) use context::NibSyntaxContextProvider;
pub(crate) use folding::compute_fold_ranges;
pub(crate) use highlighter::NibSyntectHighlighter;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

struct NibLanguageInstalled;
impl Global for NibLanguageInstalled {}

pub(crate) fn canonical_language(name: &str) -> SharedString {
    let lower = name.to_lowercase();
    match lower.as_str() {
        "plain" | "plaintext" => "text".into(),
        "sh" | "zsh" => "bash".into(),
        "c++" => "cpp".into(),
        "cs" => "csharp".into(),
        "ex" => "elixir".into(),
        "js" | "mjs" | "cjs" => "javascript".into(),
        "kt" | "kts" | "ktm" => "kotlin".into(),
        "makefile" => "make".into(),
        "md" | "mdx" | "mdown" | "mkd" => "markdown".into(),
        "markdown-inline" => "markdown_inline".into(),
        "php3" | "php4" | "php5" | "phtml" => "php".into(),
        "protobuf" => "proto".into(),
        "py" | "pyi" => "python".into(),
        "rb" => "ruby".into(),
        "rs" => "rust".into(),
        "ts" | "mts" | "cts" => "typescript".into(),
        "yml" => "yaml".into(),
        _ => lower.into(),
    }
}

pub(crate) fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = &*SYNTAXES;
    let canonical = canonical_language(language);
    let alias = match canonical.as_ref() {
        "text" => return None,
        "jsonc" => "json",
        "scss" => "css",
        "csharp" => "cs",
        "make" => "Makefile",
        "markdown_inline" => "md",
        "embedded_template" | "ejs" => "erb",
        other => other,
    };
    [language, canonical.as_ref(), alias]
        .into_iter()
        .find_map(|token| syntaxes.find_syntax_by_token(token))
        .filter(|syntax| syntax.name != "Plain Text")
}

pub(crate) fn highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        let canonical = canonical_language(language);
        find_syntax(language)
            .map(|syntax| Box::new(NibSyntectHighlighter::new(canonical, syntax)) as _)
    })
}

struct NibLanguages {
    defaults: HashMap<&'static str, Rc<LanguageConfig>>,
    fallback: Rc<LanguageConfig>,
}

impl LanguageProvider for NibLanguages {
    fn language_name(&self, name: &str) -> SharedString {
        canonical_language(name)
    }

    fn config(&self, name: &str) -> Rc<LanguageConfig> {
        self.defaults.get(name).unwrap_or(&self.fallback).clone()
    }

    fn syntax_context_provider(&self, name: &str) -> Option<Rc<dyn SyntaxContextProvider>> {
        let canonical = canonical_language(name);
        if canonical == "text" {
            return None;
        }
        Some(Rc::new(NibSyntaxContextProvider::for_language(
            canonical.as_ref(),
        )))
    }
}

pub(crate) fn install_language_provider(cx: &mut App) {
    if cx.has_global::<NibLanguageInstalled>() {
        return;
    }
    cx.set_global(NibLanguageInstalled);
    let json_cfg = Rc::new(default_language_config("json"));
    let defaults = [
        ("text", Rc::new(default_language_config("text"))),
        ("json", json_cfg.clone()),
        ("jsonc", json_cfg),
        ("python", Rc::new(default_language_config("python"))),
    ]
    .into_iter()
    .collect();
    set_language_provider(
        Rc::new(NibLanguages {
            defaults,
            fallback: Rc::new(LanguageConfig::default()),
        }),
        cx,
    );
}

fn default_language_config(language: &str) -> LanguageConfig {
    static PYTHON_INDENT: LazyLock<IndentationRules> = LazyLock::new(|| {
        IndentationRules::new(
            Regex::new(r"[\{\(\[:]\s*$").expect("valid python increase indent regex"),
            Regex::new(r"^\s*[\}\)\]]").expect("valid python decrease indent regex"),
        )
    });
    match language {
        "text" => LanguageConfig::default()
            .brackets([])
            .auto_closing_pairs([]),
        "json" => LanguageConfig::default()
            .brackets([BracketPair::new("{", "}"), BracketPair::new("[", "]")])
            .auto_closing_pairs(
                [
                    AutoClosingPair::new("{", "}"),
                    AutoClosingPair::new("[", "]"),
                    AutoClosingPair::new("\"", "\""),
                ]
                .into_iter()
                .map(|p| p.not_in([SyntaxContext::String, SyntaxContext::Comment])),
            ),
        "python" => LanguageConfig::default().indentation_rules(PYTHON_INDENT.clone()),
        _ => LanguageConfig::default(),
    }
}
