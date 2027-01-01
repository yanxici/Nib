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

    if let Some(captures) = regex.captures_at(text, target_byte)
        && let Some(found) = captures.get(0)
        && found.start() == target_byte
        && found.start() != found.end()
        && (!options.whole_word || whole_word_match(text, found.start(), found.end()))
    {
        output.push_str(&text[..found.start()]);
        if options.regex {
            captures.expand(replacement, &mut output);
        } else {
            output.push_str(replacement);
        }
        output.push_str(&text[found.end()..]);
        return Ok(Some(output));
    }
    Ok(None)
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

// Exact Unicode 15.0.0 General Category M (Mn | Mc | Me) ranges.
const COMBINING_MARK_RANGES: &[(u32, u32)] = &[
    (0x0300, 0x036F),
    (0x0483, 0x0489),
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x0711, 0x0711),
    (0x0730, 0x074A),
    (0x07A6, 0x07B0),
    (0x07EB, 0x07F3),
    (0x07FD, 0x07FD),
    (0x0816, 0x0819),
    (0x081B, 0x0823),
    (0x0825, 0x0827),
    (0x0829, 0x082D),
    (0x0859, 0x085B),
    (0x0898, 0x089F),
    (0x08CA, 0x08E1),
    (0x08E3, 0x0903),
    (0x093A, 0x093C),
    (0x093E, 0x094F),
    (0x0951, 0x0957),
    (0x0962, 0x0963),
    (0x0981, 0x0983),
    (0x09BC, 0x09BC),
    (0x09BE, 0x09C4),
    (0x09C7, 0x09C8),
    (0x09CB, 0x09CD),
    (0x09D7, 0x09D7),
    (0x09E2, 0x09E3),
    (0x09FE, 0x09FE),
    (0x0A01, 0x0A03),
    (0x0A3C, 0x0A3C),
    (0x0A3E, 0x0A42),
    (0x0A47, 0x0A48),
    (0x0A4B, 0x0A4D),
    (0x0A51, 0x0A51),
    (0x0A70, 0x0A71),
    (0x0A75, 0x0A75),
    (0x0A81, 0x0A83),
    (0x0ABC, 0x0ABC),
    (0x0ABE, 0x0AC5),
    (0x0AC7, 0x0AC9),
    (0x0ACB, 0x0ACD),
    (0x0AE2, 0x0AE3),
    (0x0AFA, 0x0AFF),
    (0x0B01, 0x0B03),
    (0x0B3C, 0x0B3C),
    (0x0B3E, 0x0B44),
    (0x0B47, 0x0B48),
    (0x0B4B, 0x0B4D),
    (0x0B55, 0x0B57),
    (0x0B62, 0x0B63),
    (0x0B82, 0x0B82),
    (0x0BBE, 0x0BC2),
    (0x0BC6, 0x0BC8),
    (0x0BCA, 0x0BCD),
    (0x0BD7, 0x0BD7),
    (0x0C00, 0x0C04),
    (0x0C3C, 0x0C3C),
    (0x0C3E, 0x0C44),
    (0x0C46, 0x0C48),
    (0x0C4A, 0x0C4D),
    (0x0C55, 0x0C56),
    (0x0C62, 0x0C63),
    (0x0C81, 0x0C83),
    (0x0CBC, 0x0CBC),
    (0x0CBE, 0x0CC4),
    (0x0CC6, 0x0CC8),
    (0x0CCA, 0x0CCD),
    (0x0CD5, 0x0CD6),
    (0x0CE2, 0x0CE3),
    (0x0CF3, 0x0CF3),
    (0x0D00, 0x0D03),
    (0x0D3B, 0x0D3C),
    (0x0D3E, 0x0D44),
    (0x0D46, 0x0D48),
    (0x0D4A, 0x0D4D),
    (0x0D57, 0x0D57),
    (0x0D62, 0x0D63),
    (0x0D81, 0x0D83),
    (0x0DCA, 0x0DCA),
    (0x0DCF, 0x0DD4),
    (0x0DD6, 0x0DD6),
    (0x0DD8, 0x0DDF),
    (0x0DF2, 0x0DF3),
    (0x0E31, 0x0E31),
    (0x0E34, 0x0E3A),
    (0x0E47, 0x0E4E),
    (0x0EB1, 0x0EB1),
    (0x0EB4, 0x0EBC),
    (0x0EC8, 0x0ECE),
    (0x0F18, 0x0F19),
    (0x0F35, 0x0F35),
    (0x0F37, 0x0F37),
    (0x0F39, 0x0F39),
    (0x0F3E, 0x0F3F),
    (0x0F71, 0x0F84),
    (0x0F86, 0x0F87),
    (0x0F8D, 0x0F97),
    (0x0F99, 0x0FBC),
    (0x0FC6, 0x0FC6),
    (0x102B, 0x103E),
    (0x1056, 0x1059),
    (0x105E, 0x1060),
    (0x1062, 0x1064),
    (0x1067, 0x106D),
    (0x1071, 0x1074),
    (0x1082, 0x108D),
    (0x108F, 0x108F),
    (0x109A, 0x109D),
    (0x135D, 0x135F),
    (0x1712, 0x1715),
    (0x1732, 0x1734),
    (0x1752, 0x1753),
    (0x1772, 0x1773),
    (0x17B4, 0x17D3),
    (0x17DD, 0x17DD),
    (0x180B, 0x180D),
    (0x180F, 0x180F),
    (0x1885, 0x1886),
    (0x18A9, 0x18A9),
    (0x1920, 0x192B),
    (0x1930, 0x193B),
    (0x1A17, 0x1A1B),
    (0x1A55, 0x1A5E),
    (0x1A60, 0x1A7C),
    (0x1A7F, 0x1A7F),
    (0x1AB0, 0x1ACE),
    (0x1B00, 0x1B04),
    (0x1B34, 0x1B44),
    (0x1B6B, 0x1B73),
    (0x1B80, 0x1B82),
    (0x1BA1, 0x1BAD),
    (0x1BE6, 0x1BF3),
    (0x1C24, 0x1C37),
    (0x1CD0, 0x1CD2),
    (0x1CD4, 0x1CE8),
    (0x1CED, 0x1CED),
    (0x1CF4, 0x1CF4),
    (0x1CF7, 0x1CF9),
    (0x1DC0, 0x1DFF),
    (0x20D0, 0x20F0),
    (0x2CEF, 0x2CF1),
    (0x2D7F, 0x2D7F),
    (0x2DE0, 0x2DFF),
    (0x302A, 0x302F),
    (0x3099, 0x309A),
    (0xA66F, 0xA672),
    (0xA674, 0xA67D),
    (0xA69E, 0xA69F),
    (0xA6F0, 0xA6F1),
    (0xA802, 0xA802),
    (0xA806, 0xA806),
    (0xA80B, 0xA80B),
    (0xA823, 0xA827),
    (0xA82C, 0xA82C),
    (0xA880, 0xA881),
    (0xA8B4, 0xA8C5),
    (0xA8E0, 0xA8F1),
    (0xA8FF, 0xA8FF),
    (0xA926, 0xA92D),
    (0xA947, 0xA953),
    (0xA980, 0xA983),
    (0xA9B3, 0xA9C0),
    (0xA9E5, 0xA9E5),
    (0xAA29, 0xAA36),
    (0xAA43, 0xAA43),
    (0xAA4C, 0xAA4D),
    (0xAA7B, 0xAA7D),
    (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB4),
    (0xAAB7, 0xAAB8),
    (0xAABE, 0xAABF),
    (0xAAC1, 0xAAC1),
    (0xAAEB, 0xAAEF),
    (0xAAF5, 0xAAF6),
    (0xABE3, 0xABEA),
    (0xABEC, 0xABED),
    (0xFB1E, 0xFB1E),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0x101FD, 0x101FD),
    (0x102E0, 0x102E0),
    (0x10376, 0x1037A),
    (0x10A01, 0x10A03),
    (0x10A05, 0x10A06),
    (0x10A0C, 0x10A0F),
    (0x10A38, 0x10A3A),
    (0x10A3F, 0x10A3F),
    (0x10AE5, 0x10AE6),
    (0x10D24, 0x10D27),
    (0x10EAB, 0x10EAC),
    (0x10EFD, 0x10EFF),
    (0x10F46, 0x10F50),
    (0x10F82, 0x10F85),
    (0x11000, 0x11002),
    (0x11038, 0x11046),
    (0x11070, 0x11070),
    (0x11073, 0x11074),
    (0x1107F, 0x11082),
    (0x110B0, 0x110BA),
    (0x110C2, 0x110C2),
    (0x11100, 0x11102),
    (0x11127, 0x11134),
    (0x11145, 0x11146),
    (0x11173, 0x11173),
    (0x11180, 0x11182),
    (0x111B3, 0x111C0),
    (0x111C9, 0x111CC),
    (0x111CE, 0x111CF),
    (0x1122C, 0x11237),
    (0x1123E, 0x1123E),
    (0x11241, 0x11241),
    (0x112DF, 0x112EA),
    (0x11300, 0x11303),
    (0x1133B, 0x1133C),
    (0x1133E, 0x11344),
    (0x11347, 0x11348),
    (0x1134B, 0x1134D),
    (0x11357, 0x11357),
    (0x11362, 0x11363),
    (0x11366, 0x1136C),
    (0x11370, 0x11374),
    (0x11435, 0x11446),
    (0x1145E, 0x1145E),
    (0x114B0, 0x114C3),
    (0x115AF, 0x115B5),
    (0x115B8, 0x115C0),
    (0x115DC, 0x115DD),
    (0x11630, 0x11640),
    (0x116AB, 0x116B7),
    (0x1171D, 0x1172B),
    (0x1182C, 0x1183A),
    (0x11930, 0x11935),
    (0x11937, 0x11938),
    (0x1193B, 0x1193E),
    (0x11940, 0x11940),
    (0x11942, 0x11943),
    (0x119D1, 0x119D7),
    (0x119DA, 0x119E0),
    (0x119E4, 0x119E4),
    (0x11A01, 0x11A0A),
    (0x11A33, 0x11A39),
    (0x11A3B, 0x11A3E),
    (0x11A47, 0x11A47),
    (0x11A51, 0x11A5B),
    (0x11A8A, 0x11A99),
    (0x11C2F, 0x11C36),
    (0x11C38, 0x11C3F),
    (0x11C92, 0x11CA7),
    (0x11CA9, 0x11CB6),
    (0x11D31, 0x11D36),
    (0x11D3A, 0x11D3A),
    (0x11D3C, 0x11D3D),
    (0x11D3F, 0x11D45),
    (0x11D47, 0x11D47),
    (0x11D8A, 0x11D8E),
    (0x11D90, 0x11D91),
    (0x11D93, 0x11D97),
    (0x11EF3, 0x11EF6),
    (0x11F00, 0x11F01),
    (0x11F03, 0x11F03),
    (0x11F34, 0x11F3A),
    (0x11F3E, 0x11F42),
    (0x13440, 0x13440),
    (0x13447, 0x13455),
    (0x16AF0, 0x16AF4),
    (0x16B30, 0x16B36),
    (0x16F4F, 0x16F4F),
    (0x16F51, 0x16F87),
    (0x16F8F, 0x16F92),
    (0x16FE4, 0x16FE4),
    (0x16FF0, 0x16FF1),
    (0x1BC9D, 0x1BC9E),
    (0x1CF00, 0x1CF2D),
    (0x1CF30, 0x1CF46),
    (0x1D165, 0x1D169),
    (0x1D16D, 0x1D172),
    (0x1D17B, 0x1D182),
    (0x1D185, 0x1D18B),
    (0x1D1AA, 0x1D1AD),
    (0x1D242, 0x1D244),
    (0x1DA00, 0x1DA36),
    (0x1DA3B, 0x1DA6C),
    (0x1DA75, 0x1DA75),
    (0x1DA84, 0x1DA84),
    (0x1DA9B, 0x1DA9F),
    (0x1DAA1, 0x1DAAF),
    (0x1E000, 0x1E006),
    (0x1E008, 0x1E018),
    (0x1E01B, 0x1E021),
    (0x1E023, 0x1E024),
    (0x1E026, 0x1E02A),
    (0x1E08F, 0x1E08F),
    (0x1E130, 0x1E136),
    (0x1E2AE, 0x1E2AE),
    (0x1E2EC, 0x1E2EF),
    (0x1E4EC, 0x1E4EF),
    (0x1E8D0, 0x1E8D6),
    (0x1E944, 0x1E94A),
    (0xE0100, 0xE01EF),
];

fn is_combining_mark(ch: char) -> bool {
    let cp = ch as u32;
    if cp < 0x0300 {
        return false;
    }
    COMBINING_MARK_RANGES
        .binary_search_by(|&(start, end)| {
            if cp < start {
                std::cmp::Ordering::Greater
            } else if cp > end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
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
