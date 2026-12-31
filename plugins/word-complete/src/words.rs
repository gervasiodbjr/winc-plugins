//! Finds the words of a text that can complete the one at the cursor.

use std::collections::{HashMap, HashSet};

/// The most candidates Winc takes from one reply.
pub const MAX_WORDS: usize = 500;
/// The shortest and longest word offered, in characters.
const LENGTH: std::ops::RangeInclusive<usize> = 3..=80;
/// How many bytes are read on each side of the cursor.
const REACH: usize = 1 << 20;

/// The words to offer, best first.
#[derive(Debug, Default)]
pub struct Found {
    pub words: Vec<String>,
    /// Whether matching words were left out.
    pub more: bool,
}

/// Whether `c` belongs to a word, as in Winc's own completion. Winc leaves out the `$` before a
/// variable in shell scripts, so `dollar` is false there.
fn in_word(c: char, dollar: bool) -> bool {
    c.is_alphanumeric() || c == '_' || (c == '$' && dollar)
}

/// The first word of `text`, such as `push` of `push(…)`.
pub fn first_word(text: &str, dollar: bool) -> Option<&str> {
    text.split(|c| !in_word(c, dollar)).find(|w| !w.is_empty())
}

/// Whether the characters of `query` occur in `word` in the same order.
fn matches(query: &str, word: &str) -> bool {
    let mut chars = word.chars();
    query.chars().all(|q| chars.any(|c| c == q))
}

/// The part of `text` around byte `cursor` that is read, without words cut at its ends.
fn window(text: &str, cursor: usize, reach: usize, dollar: bool) -> &str {
    let mut from = cursor.saturating_sub(reach);
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = cursor.saturating_add(reach).min(text.len());
    while !text.is_char_boundary(to) {
        to += 1;
    }
    let word = |c| in_word(c, dollar);
    let mut part = &text[from..to];
    if text[..from].ends_with(word) {
        part = part.trim_start_matches(word);
    }
    if text[to..].starts_with(word) {
        part = part.trim_end_matches(word);
    }
    part
}

/// The words of `text` that match what is typed before byte `cursor`, except those in `known`.
pub fn find(text: &str, cursor: usize, dollar: bool, known: &HashSet<&str>) -> Found {
    let typed = text[..cursor]
        .rsplit(|c| !in_word(c, dollar))
        .next()
        .unwrap_or_default();
    let query = typed.to_lowercase();

    // Distance to the nearest use and number of uses.
    let mut uses: HashMap<&str, (usize, usize)> = HashMap::new();
    for word in window(text, cursor, REACH, dollar).split(|c| !in_word(c, dollar)) {
        let start = word.as_ptr() as usize - text.as_ptr() as usize;
        let end = start + word.len();
        // The word being typed is no suggestion for itself.
        if word.is_empty() || (start <= cursor && cursor <= end) {
            continue;
        }
        let distance = if end < cursor {
            cursor - end
        } else {
            start - cursor
        };
        let seen = uses.entry(word).or_insert((distance, 0));
        seen.0 = seen.0.min(distance);
        seen.1 += 1;
    }

    let mut ranked: Vec<_> = uses
        .into_iter()
        .filter(|(word, _)| {
            !word.starts_with(|c: char| c.is_numeric())
                && LENGTH.contains(&word.chars().count())
                && *word != typed
                && !known.contains(word)
        })
        .filter_map(|(word, (distance, count))| {
            let lower = word.to_lowercase();
            matches(&query, &lower).then(|| (!lower.starts_with(&query), distance / count, word))
        })
        .collect();
    ranked.sort_unstable();
    Found {
        more: ranked.len() > MAX_WORDS,
        words: (ranked.into_iter().take(MAX_WORDS))
            .map(|(.., word)| word.to_owned())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words offered at the `|` in `text`.
    fn at(text: &str) -> Vec<String> {
        let cursor = text.find('|').unwrap();
        find(&text.replace('|', ""), cursor, true, &HashSet::new()).words
    }

    #[test]
    fn offers_matching_words_nearest_first() {
        assert_eq!(
            at("total_far\n\n\ntotal_near to|"),
            ["total_near", "total_far"]
        );
        assert_eq!(at("co| later comum"), ["comum"]);
    }

    #[test]
    fn frequent_words_beat_slightly_nearer_ones() {
        assert_eq!(
            at("value_a value_a value_a value_b and more text v|"),
            ["value_a", "value_b"]
        );
    }

    #[test]
    fn keeps_accents_and_ignores_case() {
        assert_eq!(at("Configuração ação conf|"), ["Configuração"]);
        assert_eq!(at("ação aç|"), ["ação"]);
    }

    #[test]
    fn matches_letters_in_order_after_prefixes() {
        assert_eq!(at("getUserName guild gu|"), ["guild", "getUserName"]);
    }

    #[test]
    fn leaves_out_short_words_numbers_and_the_typed_word() {
        assert_eq!(at("ab 123abc abc| abc"), Vec::<String>::new());
        assert_eq!(at("ab 1ab abcd a|"), ["abcd"]);
        assert_eq!(at("other wo|rd"), Vec::<String>::new());
    }

    #[test]
    fn leaves_out_known_words() {
        let known = HashSet::from(["alpha"]);
        assert_eq!(find("alpha alpine al", 15, true, &known).words, ["alpine"]);
    }

    #[test]
    fn follows_the_dollar_rule_of_the_language() {
        let none = HashSet::new();
        assert_eq!(find("$name $na", 9, true, &none).words, ["$name"]);
        assert_eq!(find("$name $na", 9, false, &none).words, ["name"]);
    }

    #[test]
    fn says_when_words_were_left_out() {
        let text: String = (0..MAX_WORDS + 1).map(|n| format!("word{n} ")).collect();
        let found = find(&text, text.len(), true, &HashSet::new());
        assert_eq!((found.words.len(), found.more), (MAX_WORDS, true));
    }

    #[test]
    fn window_does_not_cut_words_or_characters() {
        let text = "início médio fim";
        let cursor = text.find("médio").unwrap();
        for reach in 0..text.len() + 2 {
            for word in window(text, cursor, reach, true).split_whitespace() {
                assert!(["início", "médio", "fim"].contains(&word), "{word}");
            }
        }
    }

    #[test]
    fn first_word_drops_what_follows_a_name() {
        assert_eq!(first_word("push(…)", true), Some("push"));
        assert_eq!(first_word("()", true), None);
    }
}
