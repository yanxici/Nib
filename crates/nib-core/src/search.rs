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

fn whole_word_match(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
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
}
