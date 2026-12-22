//! Saved Costco pages. They come from outside, so Corg only ever reads
//! them: it never runs them or shows them as pages.

use scraper::{Html, Node};

const REMOVED: &str = "[removed]";

/// Words in the name of something that holds a credential.
const SECRET_NAMES: [&str; 8] = [
    "token", "auth", "csrf", "secret", "session", "password", "jwt", "cookie",
];

/// Whether a text file is a web page.
pub fn is_page(text: &str) -> bool {
    let start = text.chars().take(4096).collect::<String>().to_lowercase();
    [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<table",
        "<div",
    ]
    .iter()
    .any(|mark| start.contains(mark))
}

/// The page as Corg keeps it: without its scripts, and without anything
/// that looks like a login token or names itself as one.
pub fn without_secrets(page: &str) -> String {
    let mut page = Html::parse_document(page);
    let nodes: Vec<_> = page.tree.nodes().map(|node| node.id()).collect();
    for id in nodes {
        let Some(mut node) = page.tree.get_mut(id) else {
            continue;
        };
        let Node::Element(element) = node.value() else {
            continue;
        };
        if element.name() == "script" {
            node.detach();
            continue;
        }
        // A field or a meta tag named after a credential holds one.
        let holds_secret = element
            .attrs
            .iter()
            .any(|(name, value)| matches!(&*name.local, "name" | "id") && names_a_secret(value));
        element.attrs.retain(|(name, _)| {
            let name = &*name.local;
            let value_of_secret = holds_secret && matches!(name, "value" | "content");
            !(value_of_secret || (!matches!(name, "name" | "id") && names_a_secret(name)))
        });
    }
    without_tokens(&page.html())
}

fn names_a_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    SECRET_NAMES.iter().any(|word| name.contains(word))
}

fn is_token_character(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

/// How many bytes at the start of a text are a signed token of the kind
/// sites keep a login in: three runs of letters and digits joined by dots,
/// the first two starting with "eyJ".
fn token_length(text: &[u8]) -> Option<usize> {
    let run = |from: usize| {
        text[from..]
            .iter()
            .take_while(|byte| is_token_character(**byte))
            .count()
    };
    if !text.starts_with(b"eyJ") {
        return None;
    }
    let header = run(0);
    if header < 8 || text.get(header) != Some(&b'.') {
        return None;
    }
    let payload = run(header + 1);
    if payload < 8 {
        return None;
    }
    let mut length = header + 1 + payload;
    if text.get(length) == Some(&b'.') {
        length += 1 + run(length + 1);
    }
    Some(length)
}

/// How many bytes at the start of a text are the word "Bearer" and the
/// credential that follows it.
fn bearer_length(text: &[u8]) -> Option<usize> {
    const WORD: &[u8] = b"bearer ";
    if text.len() < WORD.len() || !text[..WORD.len()].eq_ignore_ascii_case(WORD) {
        return None;
    }
    let credential = text[WORD.len()..]
        .iter()
        .take_while(|byte| {
            is_token_character(**byte) || matches!(**byte, b'.' | b'~' | b'+' | b'/' | b'=')
        })
        .count();
    (credential >= 8).then_some(WORD.len() + credential)
}

/// Replaces everything in a text that looks like a login token.
fn without_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut cleaned = String::with_capacity(text.len());
    let mut kept_from = 0;
    let mut at = 0;
    while at < bytes.len() {
        // A token is plain ASCII, so it starts and ends between characters.
        let starts_word = at == 0 || !is_token_character(bytes[at - 1]);
        let found = if starts_word {
            token_length(&bytes[at..]).or_else(|| bearer_length(&bytes[at..]))
        } else {
            None
        };
        match found {
            Some(length) => {
                cleaned.push_str(&text[kept_from..at]);
                cleaned.push_str(REMOVED);
                at += length;
                kept_from = at;
            }
            None => at += 1,
        }
    }
    cleaned.push_str(&text[kept_from..]);
    cleaned
}
