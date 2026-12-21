use std::collections::{BTreeSet, HashSet};
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;
pub fn normalize(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            '\u{064b}'..='\u{065f}' | '\u{0670}' | '\u{0640}' => None,
            '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => Some('\u{0627}'),
            '\u{0649}' | '\u{0626}' => Some('\u{064a}'),
            '\u{0629}' => Some('\u{0647}'),
            '\u{0624}' => Some('\u{0648}'),
            '\u{0660}'..='\u{0669}' => char::from_u32(c as u32 - 0x660 + 0x30),
            '\u{06f0}'..='\u{06f9}' => char::from_u32(c as u32 - 0x6f0 + 0x30),
            c if c.is_alphanumeric() => Some(c),
            _ => Some(' '),
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn stem(token: &str) -> &str {
    for prefix in [
        "\u{0648}\u{0627}\u{0644}",
        "\u{0628}\u{0627}\u{0644}",
        "\u{0641}\u{0627}\u{0644}",
        "\u{0627}\u{0644}",
        "\u{0644}\u{0644}",
        "\u{0644}",
    ] {
        if let Some(rest) = token.strip_prefix(prefix)
            && rest.chars().count() >= 3
            && rest.chars().all(|c| ('\u{0600}'..='\u{06ff}').contains(&c))
        {
            return rest;
        }
    }
    token
}
pub fn terms(text: &str) -> Vec<String> {
    static STOPWORDS: OnceLock<HashSet<String>> = OnceLock::new();
    let stopwords = STOPWORDS.get_or_init(|| {
        [
            "the",
            "a",
            "an",
            "and",
            "or",
            "of",
            "in",
            "what",
            "is",
            "are",
            "do",
            "does",
            "did",
            "you",
            "your",
            "we",
            "our",
            "i",
            "my",
            "me",
            "it",
            "this",
            "that",
            "these",
            "those",
            "how",
            "when",
            "where",
            "why",
            "who",
            "which",
            "can",
            "could",
            "will",
            "would",
            "should",
            "to",
            "for",
            "on",
            "at",
            "by",
            "with",
            "from",
            "about",
            "have",
            "has",
            "had",
            "be",
            "been",
            "was",
            "were",
            "not",
            "no",
            "yes",
            "please",
            "tell",
            "there",
            "their",
            "they",
            "them",
            "if",
            "as",
            "but",
            "so",
            "than",
            "then",
            "get",
            "any",
            "some",
            "من",
            "في",
            "على",
            "إلى",
            "عن",
            "ما",
            "ماذا",
            "هل",
            "كيف",
            "متى",
            "أين",
            "لماذا",
            "كم",
            "هذا",
            "هذه",
            "ذلك",
            "تلك",
            "الذي",
            "التي",
            "هو",
            "هي",
            "هم",
            "نحن",
            "أنا",
            "أنت",
            "و",
            "أو",
            "ثم",
            "لكن",
            "أن",
            "إن",
            "كان",
            "كانت",
            "مع",
            "لا",
            "نعم",
            "كل",
            "بعض",
            "هناك",
            "لدي",
            "لديكم",
        ]
        .into_iter()
        .map(normalize)
        .collect()
    });
    normalize(text)
        .split_whitespace()
        .filter(|t| !stopwords.contains(*t))
        .map(|t| stem(t).to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
pub fn index_text(text: &str) -> String {
    let n = normalize(text);
    let stems = n.split_whitespace().map(stem).collect::<Vec<_>>().join(" ");
    format!("{n} {stems}")
}
pub fn match_expression(text: &str) -> Option<String> {
    let terms = terms(text);
    if terms.is_empty() {
        None
    } else {
        Some(
            terms
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" OR "),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arabic_question_keeps_only_meaningful_terms() {
        assert_eq!(terms("ما هي سياسة الاسترجاع؟"), terms("سياسة استرجاع"));
        assert_eq!(terms("هل هذا من؟"), Vec::<String>::new());
    }
}
