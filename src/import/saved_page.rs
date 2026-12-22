//! Saved Costco pages. They come from outside, so Corg only ever reads
//! them: it never runs them or shows them as pages.

use scraper::{Html, Node};

const REMOVED: &str = "[removed]";

/// Words in the name of something that holds a credential.
const SECRET_NAMES: [&str; 12] = [
    "token",
    "auth",
    "csrf",
    "secret",
    "session",
    "password",
    "jwt",
    "cookie",
    "apikey",
    "api_key",
    "api-key",
    "credential",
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

/// The page as Corg keeps it: without its scripts and comments, and without
/// anything that looks like a login token or names itself as one.
///
/// What names itself is removed wherever it is: a field or attribute named
/// after a credential, and a value given under such a name in an attribute
/// value or in the text, whether as part of an address (`?access_token=…`),
/// as JSON (`{"idToken": "…"}`) or as plain `name=value` or `name: value`.
/// What only looks like one is a signed token or follows the word Bearer.
/// A credential that neither has a telling name nor a telling shape cannot
/// be told from other text, and stays.
pub fn without_secrets(page: &str) -> String {
    let mut page = Html::parse_document(page);
    let nodes: Vec<_> = page.tree.nodes().map(|node| node.id()).collect();
    for id in nodes {
        let Some(mut node) = page.tree.get_mut(id) else {
            continue;
        };
        match node.value() {
            // Nobody reads a comment on the page, and it can hold anything.
            Node::Comment(_) => node.detach(),
            Node::Text(text) => {
                let cleaned = without_named_secrets(&text.text);
                text.text = cleaned.into();
            }
            Node::Element(element) if element.name() == "script" => node.detach(),
            Node::Element(element) => {
                // A field or a meta tag named after a credential holds one.
                let holds_secret = element.attrs.iter().any(|(name, value)| {
                    matches!(&*name.local, "name" | "id") && names_a_secret(value)
                });
                element.attrs.retain(|(name, _)| {
                    let name = &*name.local;
                    let value_of_secret = holds_secret && matches!(name, "value" | "content");
                    !(value_of_secret || (!matches!(name, "name" | "id") && names_a_secret(name)))
                });
                for (_, value) in &mut element.attrs {
                    let cleaned = without_named_secrets(value);
                    *value = cleaned.into();
                }
            }
            _ => {}
        }
    }
    without_tokens(&page.html())
}

/// A text without the values it gives under the name of a credential. A
/// text that is JSON is read as JSON, so that a whole object or list under
/// such a name goes.
fn without_named_secrets(text: &str) -> String {
    let trimmed = text.trim_start();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(mut json) = serde_json::from_str::<serde_json::Value>(text)
    {
        remove_named_from_json(&mut json);
        return json.to_string();
    }
    without_named_values(text)
}

fn remove_named_from_json(json: &mut serde_json::Value) {
    match json {
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                if names_a_secret(name) {
                    *value = REMOVED.into();
                } else {
                    remove_named_from_json(value);
                }
            }
        }
        serde_json::Value::Array(values) => values.iter_mut().for_each(remove_named_from_json),
        serde_json::Value::String(text) => *text = without_named_secrets(text),
        _ => {}
    }
}

fn is_name_character(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'[' | b']')
}

/// Replaces each value that a text gives under the name of a credential:
/// the name, an `=` or a `:`, and the value, with or without quotes and
/// spaces around them. That is how an address carries a token in its query
/// or after its `#`, and how JSON and settings do.
fn without_named_values(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_quote = |byte: u8| matches!(byte, b'"' | b'\'');
    let mut cleaned = String::with_capacity(text.len());
    let mut kept_from = 0;
    let mut at = 0;
    while at < bytes.len() {
        if !is_name_character(bytes[at]) {
            at += 1;
            continue;
        }
        // Names and what separates them from values are plain ASCII, so
        // every cut here falls between characters.
        let name_end = at
            + bytes[at..]
                .iter()
                .take_while(|byte| is_name_character(**byte))
                .count();
        let name = &text[at..name_end];
        at = name_end;
        if !names_a_secret(name) {
            continue;
        }
        let spaces = |from: usize| {
            bytes[from..]
                .iter()
                .take_while(|byte| **byte == b' ')
                .count()
        };
        let mut value = name_end;
        // The quote that closes a quoted name.
        if bytes.get(value).copied().is_some_and(is_quote) {
            value += 1;
        }
        value += spaces(value);
        if !matches!(bytes.get(value), Some(b'=' | b':')) {
            continue;
        }
        value += 1;
        value += spaces(value);
        let quote = bytes.get(value).copied().filter(|byte| is_quote(*byte));
        if quote.is_some() {
            value += 1;
        }
        let ends_value = |byte: &u8| match quote {
            Some(quote) => *byte == quote,
            None => {
                byte.is_ascii_whitespace()
                    || matches!(
                        byte,
                        b'&' | b'"' | b'\'' | b'<' | b'>' | b'#' | b';' | b',' | b')' | b'}' | b']'
                    )
            }
        };
        let value_end = value
            + bytes[value..]
                .iter()
                .take_while(|byte| !ends_value(byte))
                .count();
        if value_end > value {
            cleaned.push_str(&text[kept_from..value]);
            cleaned.push_str(REMOVED);
            kept_from = value_end;
            at = value_end;
        }
    }
    cleaned.push_str(&text[kept_from..]);
    cleaned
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
