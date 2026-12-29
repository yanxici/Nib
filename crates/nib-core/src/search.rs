use std::sync::OnceLock;

use regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
}

pub fn find_all(
    text: &str,
    query: &str,
    options: SearchOptions,
    limit: usize,
) -> Result<SearchResult, String> {
    if query.is_empty() {
        return Ok(SearchResult {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let regex = build_regex(query, options)?;
    let mut matches = Vec::new();
    let mut truncated = false;
    let mut byte_cursor = 0usize;
    let mut char_cursor = 0usize;

    if options.regex && options.whole_word {
        let anchored = build_anchored_regex(query, options)?;
        let mut pos = 0usize;
        while pos < text.len() {
            let Some(found) = regex.find_at(text, pos) else {
                break;
            };
            let (s, e) = (found.start(), found.end());
            if s == e {
                pos = next_char_boundary(text, s);
                continue;
            }
            let match_end = if whole_word_match(text, s, e) {
                Some(e)
            } else if !before_is_word(text, s) && after_is_word(text, e) {
                let w_end = word_end_after(text, e);
                (w_end > e && anchored.is_match(&text[s..w_end])).then_some(w_end)
            } else {
                None
            };
            if let Some(end_byte) = match_end {
                let start = char_cursor + text[byte_cursor..s].chars().count();
                let end = start + text[s..end_byte].chars().count();
                byte_cursor = end_byte;
                char_cursor = end;
                if matches.len() == limit {
                    truncated = true;
                    break;
                }
                matches.push(SearchMatch { start, end });
                pos = end_byte;
            } else {
                pos = next_char_boundary(text, s);
            }
        }
        return Ok(SearchResult { matches, truncated });
    }

    for found in regex.find_iter(text) {
        if found.start() == found.end() {
            continue;
        }
        if options.whole_word && !whole_word_match(text, found.start(), found.end()) {
            continue;
        }
        let start = char_cursor + text[byte_cursor..found.start()].chars().count();
        let end = start + text[found.start()..found.end()].chars().count();
        byte_cursor = found.end();
        char_cursor = end;
        if matches.len() == limit {
            truncated = true;
            break;
        }
        matches.push(SearchMatch { start, end });
    }
    Ok(SearchResult { matches, truncated })
}

pub fn replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    options: SearchOptions,
) -> Result<(String, usize), String> {
    if query.is_empty() {
        return Ok((text.to_string(), 0));
    }
    let regex = build_regex(query, options)?;
    let mut output = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut count = 0usize;

    if options.regex && options.whole_word {
        let anchored = build_anchored_regex(query, options)?;
        let mut pos = 0usize;
        while pos < text.len() {
            let Some(captures) = regex.captures_at(text, pos) else {
                break;
            };
            let Some(found) = captures.get(0) else {
                break;
            };
            let (s, e) = (found.start(), found.end());
            if s == e {
                pos = next_char_boundary(text, s);
                continue;
            }
            if whole_word_match(text, s, e) {
                output.push_str(&text[last..s]);
                captures.expand(replacement, &mut output);
                last = e;
                count += 1;
                pos = e;
            } else if !before_is_word(text, s) && after_is_word(text, e) {
                let w_end = word_end_after(text, e);
                if w_end > e
                    && let Some(alt_caps) = anchored.captures(&text[s..w_end])
                {
                    output.push_str(&text[last..s]);
                    alt_caps.expand(replacement, &mut output);
                    last = w_end;
                    count += 1;
                    pos = w_end;
                } else {
                    pos = next_char_boundary(text, s);
                }
            } else {
                pos = next_char_boundary(text, s);
            }
        }
        if count == 0 {
            return Ok((text.to_string(), 0));
        }
        output.push_str(&text[last..]);
        return Ok((output, count));
    }

    for captures in regex.captures_iter(text) {
        let Some(found) = captures.get(0) else {
            continue;
        };
        if found.start() == found.end() {
            continue;
        }
        if options.whole_word && !whole_word_match(text, found.start(), found.end()) {
            continue;
        }
        output.push_str(&text[last..found.start()]);
        if options.regex {
            captures.expand(replacement, &mut output);
        } else {
            output.push_str(replacement);
        }
        last = found.end();
        count += 1;
    }
    if count == 0 {
        return Ok((text.to_string(), 0));
    }
    output.push_str(&text[last..]);
    Ok((output, count))
}

pub fn replace_one(
    text: &str,
    query: &str,
    replacement: &str,
    options: SearchOptions,
    target_start: usize,
) -> Result<Option<String>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let regex = build_regex(query, options)?;
    let target_byte = char_to_byte(text, target_start);
    let mut output = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut replaced = false;

    if options.regex && options.whole_word {
        let anchored = build_anchored_regex(query, options)?;
        if let Some(captures) = regex.captures_at(text, target_byte)
            && let Some(found) = captures.get(0)
            && found.start() == target_byte
            && found.start() != found.end()
        {
            let (s, e) = (found.start(), found.end());
            if whole_word_match(text, s, e) {
                output.push_str(&text[..s]);
                captures.expand(replacement, &mut output);
                output.push_str(&text[e..]);
                return Ok(Some(output));
            }
            if !before_is_word(text, s) && after_is_word(text, e) {
                let w_end = word_end_after(text, e);
                if w_end > e
                    && let Some(alt_caps) = anchored.captures(&text[s..w_end])
                {
                    output.push_str(&text[..s]);
                    alt_caps.expand(replacement, &mut output);
                    output.push_str(&text[w_end..]);
                    return Ok(Some(output));
                }
            }
        }
        return Ok(None);
    }

    for captures in regex.captures_iter(text) {
        let Some(found) = captures.get(0) else {
            continue;
        };
        if found.start() != target_byte {
            continue;
        }
        if found.start() == found.end()
            || (options.whole_word && !whole_word_match(text, found.start(), found.end()))
        {
            return Ok(None);
        }
        output.push_str(&text[last..found.start()]);
        if options.regex {
            captures.expand(replacement, &mut output);
        } else {
            output.push_str(replacement);
        }
        last = found.end();
        replaced = true;
        break;
    }
    if !replaced {
        return Ok(None);
    }
    output.push_str(&text[last..]);
    Ok(Some(output))
}

fn build_regex(query: &str, options: SearchOptions) -> Result<Regex, String> {
    let pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|error| format!("正则错误: {error}"))
}

fn build_anchored_regex(query: &str, options: SearchOptions) -> Result<Regex, String> {
    let pattern = format!(r"\A(?:{query})\z");
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|error| format!("正则错误: {error}"))
}

fn next_char_boundary(text: &str, pos: usize) -> usize {
    if pos >= text.len() {
        return text.len();
    }
    pos + text[pos..].chars().next().map_or(1, char::len_utf8)
}

fn word_end_after(text: &str, pos: usize) -> usize {
    let mut end = pos;
    for ch in text[pos..].chars() {
        if is_word(ch) {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn before_is_word(text: &str, start: usize) -> bool {
    text[..start].chars().next_back().is_some_and(is_word)
}

fn after_is_word(text: &str, end: usize) -> bool {
    text[end..].chars().next().is_some_and(is_word)
}

fn whole_word_match(text: &str, start: usize, end: usize) -> bool {
    !before_is_word(text, start) && !after_is_word(text, end)
}

fn is_combining_mark(ch: char) -> bool {
    static COMBINING_MARK_RE: OnceLock<Regex> = OnceLock::new();
    if ch.is_ascii() {
        return false;
    }
    let re = COMBINING_MARK_RE
        .get_or_init(|| Regex::new(r"^\p{M}$").expect("valid combining mark regex"));
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    re.is_match(s)
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || is_combining_mark(character)
}

fn char_to_byte(text: &str, char_offset: usize) -> usize {
    if char_offset == 0 {
        return 0;
    }
    text.char_indices()
        .nth(char_offset)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_literal_case_insensitively_and_filters_whole_words() {
        let text = "Alpha alpha alphabet ALPHA";
        let all = find_all(text, "alpha", SearchOptions::default(), 100).unwrap();
        assert_eq!(all.matches.len(), 4);
        let words = find_all(
            text,
            "alpha",
            SearchOptions {
                whole_word: true,
                ..SearchOptions::default()
            },
            100,
        )
        .unwrap();
        assert_eq!(words.matches.len(), 3);
        assert_eq!(words.matches[0], SearchMatch { start: 0, end: 5 });
    }

    #[test]
    fn finds_regex_and_expands_capture_groups() {
        let text = "name=Ada\nname=Grace\n";
        let options = SearchOptions {
            regex: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let found = find_all(text, r"name=(\w+)", options, 100).unwrap();
        assert_eq!(found.matches.len(), 2);
        let (replaced, count) = replace_all(text, r"name=(\w+)", "user=$1", options).unwrap();
        assert_eq!(count, 2);
        assert_eq!(replaced, "user=Ada\nuser=Grace\n");
    }

    #[test]
    fn replaces_only_the_target_match() {
        let text = "one two one";
        let options = SearchOptions::default();
        let replaced = replace_one(text, "one", "1", options, 8).unwrap().unwrap();
        assert_eq!(replaced, "one two 1");
        assert!(replace_one(text, "one", "1", options, 3).unwrap().is_none());
    }

    #[test]
    fn reports_invalid_regex_and_limits_results() {
        let options = SearchOptions {
            regex: true,
            ..SearchOptions::default()
        };
        assert!(find_all("abc", "(", options, 10).is_err());
        let found = find_all("a a a a", "a", SearchOptions::default(), 2).unwrap();
        assert_eq!(found.matches.len(), 2);
        assert!(found.truncated);
    }

    #[test]
    fn regex_whole_word_matches_longer_alternation_branch() {
        let options = SearchOptions {
            regex: true,
            whole_word: true,
            case_sensitive: true,
        };
        let res = find_all("ab", "a|ab", options, 100).unwrap();
        assert_eq!(res.matches, vec![SearchMatch { start: 0, end: 2 }]);

        let (replaced, count) = replace_all("ab cd ab", "(a)|(ab)", "[$1|$2]", options).unwrap();
        assert_eq!(count, 2);
        assert_eq!(replaced, "[|ab] cd [|ab]");

        let one = replace_one("ab ab", "(a)|(ab)", "<$2>", options, 3)
            .unwrap()
            .unwrap();
        assert_eq!(one, "ab <ab>");
    }

    #[test]
    fn whole_word_treats_unicode_combining_marks_as_word_chars() {
        let options = SearchOptions {
            whole_word: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let res = find_all("cafe\u{301} cafe", "cafe", options, 100).unwrap();
        assert_eq!(res.matches, vec![SearchMatch { start: 6, end: 10 }]);
    }
}
