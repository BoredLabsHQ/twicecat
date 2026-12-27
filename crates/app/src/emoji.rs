//! Emoji lookups for the composer and the reaction picker.

pub const MAX_SUGGESTIONS: usize = 8;

/// The newest Unicode emoji version offered: the systems' fonts have no picture
/// for newer ones yet, which would show as empty boxes.
const NEWEST_VERSION: u32 = 15;

fn offered() -> impl Iterator<Item = &'static emojis::Emoji> {
    emojis::iter().filter(|emoji| emoji.emoji_version().major() <= NEWEST_VERSION)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suggestion {
    pub glyph: &'static str,
    /// The shortcode that matched, without colons.
    pub shortcode: &'static str,
}

pub fn is_shortcode_char(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '_' | '+' | '-')
}

/// Emojis one of whose shortcodes starts with `query`: an exact shortcode first,
/// then in CLDR order.
pub fn suggest(query: &str) -> Vec<Suggestion> {
    if query.is_empty() || !query.chars().all(is_shortcode_char) {
        return Vec::new();
    }
    let mut found: Vec<Suggestion> = Vec::with_capacity(MAX_SUGGESTIONS);
    if let Some(emoji) = emojis::get_by_shortcode(query)
        && let Some(shortcode) = emoji.shortcodes().find(|code| *code == query)
    {
        found.push(Suggestion {
            glyph: emoji.as_str(),
            shortcode,
        });
    }
    for emoji in offered() {
        if found.len() == MAX_SUGGESTIONS {
            break;
        }
        if found.iter().any(|s| s.glyph == emoji.as_str()) {
            continue;
        }
        if let Some(shortcode) = emoji.shortcodes().find(|code| code.starts_with(query)) {
            found.push(Suggestion {
                glyph: emoji.as_str(),
                shortcode,
            });
        }
    }
    found
}

/// The emoji for a complete `:shortcode:`.
pub fn exact(token: &str) -> Option<&'static str> {
    let code = token.strip_prefix(':')?.strip_suffix(':')?;
    if code.is_empty() || !code.chars().all(is_shortcode_char) {
        return None;
    }
    emojis::get_by_shortcode(code).map(emojis::Emoji::as_str)
}

pub const MAX_PICKER_RESULTS: usize = 64;

/// In characters; the rest of a longer query is ignored.
const MAX_PICKER_QUERY: usize = 64;

pub const QUICK_REACTIONS: [&str; 8] = [
    "\u{1F44D}",
    "\u{2764}\u{FE0F}",
    "\u{1F602}",
    "\u{1F62E}",
    "\u{1F622}",
    "\u{1F389}",
    "\u{1F440}",
    "\u{2705}",
];

/// An empty query gives the quick row and the first group. Otherwise an emoji
/// matches when the query is part of its name or of a shortcode, in CLDR order.
pub fn picker_results(query: &str) -> Vec<&'static str> {
    let query: String = query
        .trim()
        .chars()
        .take(MAX_PICKER_QUERY)
        .flat_map(char::to_lowercase)
        .collect();
    let mut found: Vec<&'static str> = Vec::with_capacity(MAX_PICKER_RESULTS);
    if query.is_empty() {
        found.extend(QUICK_REACTIONS);
        for emoji in offered().filter(|e| e.group() == emojis::Group::SmileysAndEmotion) {
            if found.len() == MAX_PICKER_RESULTS {
                break;
            }
            if !found.contains(&emoji.as_str()) {
                found.push(emoji.as_str());
            }
        }
        return found;
    }
    for emoji in offered() {
        if found.len() == MAX_PICKER_RESULTS {
            break;
        }
        if emoji.name().to_lowercase().contains(&query)
            || emoji.shortcodes().any(|code| code.contains(&query))
        {
            found.push(emoji.as_str());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_picker_query_gives_the_quick_row_then_the_first_group() {
        let found = picker_results("");
        assert_eq!(found[..8], QUICK_REACTIONS);
        assert!(found.len() > 8 && found.len() <= MAX_PICKER_RESULTS);
        assert!(found.contains(&"\u{1F600}"), "group 1 starts with grinning");
        let mut sorted = found.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), found.len(), "each emoji once");
        assert_eq!(picker_results("  "), found, "blank is empty");
    }

    #[test]
    fn a_picker_query_matches_names_and_shortcodes_and_is_capped() {
        assert!(picker_results("smile").contains(&"\u{1F604}"));
        assert!(
            picker_results("  THUMBS ").contains(&"\u{1F44D}"),
            "by name"
        );
        assert!(picker_results("e").len() == MAX_PICKER_RESULTS);
        assert!(picker_results("zzzzqqqq").is_empty());
        let long = "e".repeat(10_000);
        assert!(picker_results(&long).len() <= MAX_PICKER_RESULTS);
    }

    #[test]
    fn a_prefix_finds_the_emoji_by_shortcode() {
        let found = suggest("smi");
        assert!(found.len() <= MAX_SUGGESTIONS);
        assert!(
            found
                .iter()
                .any(|s| s.glyph == "\u{1F604}" && s.shortcode == "smile"),
            "{found:?}"
        );
    }

    #[test]
    fn an_exact_shortcode_comes_first_and_the_list_is_capped() {
        let found = suggest("smile");
        assert_eq!(found[0].shortcode, "smile");
        assert!(suggest("s").len() == MAX_SUGGESTIONS);
    }

    #[test]
    fn bad_queries_find_nothing() {
        assert!(suggest("").is_empty());
        assert!(suggest("SMI").is_empty());
        assert!(suggest("sm i").is_empty());
        assert!(suggest("zzzzqqqq").is_empty());
    }

    #[test]
    fn emoji_the_fonts_cannot_draw_are_not_offered() {
        assert!(emojis::get("\u{1FAEB}").is_some(), "Unicode 18");
        assert!(!picker_results("").contains(&"\u{1FAEB}"));
        assert!(picker_results("cracking face").is_empty());
        assert!(picker_results("").contains(&"\u{1FAE0}"), "Unicode 14");
    }

    #[test]
    fn each_emoji_is_listed_once() {
        let found = suggest("la");
        let mut glyphs: Vec<_> = found.iter().map(|s| s.glyph).collect();
        glyphs.sort_unstable();
        glyphs.dedup();
        assert_eq!(glyphs.len(), found.len());
    }

    #[test]
    fn exact_resolves_a_colon_wrapped_shortcode() {
        assert_eq!(exact(":smile:"), Some("\u{1F604}"));
        assert_eq!(exact(":rocket:"), Some("\u{1F680}"));
        assert_eq!(exact("smile"), None);
        assert_eq!(exact(":smile"), None);
        assert_eq!(exact(":nope_nope:"), None);
        assert_eq!(exact("::"), None);
    }
}
