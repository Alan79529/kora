//! Domain-term extraction for ASR prompts.

const GLOSSARY_PREFIX: &str = "术语：";

/// Budgeted glossary prompt built from memories and indexed vault documents.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DomainGlossary {
    pub prompt: String,
    pub terms: Vec<String>,
    pub estimated_tokens: usize,
    pub budget_tokens: usize,
}

pub(crate) fn assemble(candidates: Vec<String>, budget_tokens: usize) -> DomainGlossary {
    if budget_tokens == 0 {
        return empty(budget_tokens);
    }
    let mut selected = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for term in candidates {
        let key = term.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        selected.push(term);
        if estimate_tokens(&render_prompt(&selected)) > budget_tokens {
            selected.pop();
            break;
        }
    }
    if selected.is_empty() {
        return empty(budget_tokens);
    }
    let prompt = render_prompt(&selected);
    let estimated_tokens = estimate_tokens(&prompt);
    DomainGlossary {
        prompt,
        terms: selected,
        estimated_tokens,
        budget_tokens,
    }
}

fn empty(budget_tokens: usize) -> DomainGlossary {
    DomainGlossary {
        prompt: String::new(),
        terms: Vec::new(),
        estimated_tokens: 0,
        budget_tokens,
    }
}

fn render_prompt(terms: &[String]) -> String {
    if terms.is_empty() {
        return String::new();
    }
    let mut prompt = String::from(GLOSSARY_PREFIX);
    prompt.push_str(&terms.join(", "));
    prompt
}

/// Conservative token count: CJK/non-ASCII chars are 1, ASCII word or symbol
/// runs cost `ceil(len / 3)`, and each comma separator costs 1. Whitespace is free.
pub(crate) fn estimate_tokens(text: &str) -> usize {
    let mut total = 0usize;
    let mut word_len = 0usize;
    let mut symbol_len = 0usize;
    for ch in text.chars() {
        if ch == ',' {
            flush_segment(&mut total, &mut word_len);
            flush_segment(&mut total, &mut symbol_len);
            total += 1;
            continue;
        }
        if ch.is_whitespace() {
            flush_segment(&mut total, &mut word_len);
            flush_segment(&mut total, &mut symbol_len);
            continue;
        }
        if !ch.is_ascii() {
            flush_segment(&mut total, &mut word_len);
            flush_segment(&mut total, &mut symbol_len);
            total += 1;
            continue;
        }
        if ch.is_ascii_alphanumeric() {
            flush_segment(&mut total, &mut symbol_len);
            word_len += 1;
            continue;
        }
        flush_segment(&mut total, &mut word_len);
        symbol_len += 1;
    }
    flush_segment(&mut total, &mut word_len);
    flush_segment(&mut total, &mut symbol_len);
    total
}

fn flush_segment(total: &mut usize, len: &mut usize) {
    if *len > 0 {
        *total += len.div_ceil(3);
        *len = 0;
    }
}

/// Technical Latin identifiers, including hyphen, underscore, dot, and plus forms.
pub(crate) fn extract_terms(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut terms = Vec::new();
    while index < bytes.len() {
        if !bytes[index].is_ascii_alphabetic() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte.is_ascii_alphanumeric() {
                index += 1;
                continue;
            }
            if matches!(byte, b'-' | b'_' | b'.')
                && index + 1 < bytes.len()
                && bytes[index + 1].is_ascii_alphanumeric()
            {
                index += 1;
                continue;
            }
            if byte == b'+' {
                while index < bytes.len() && bytes[index] == b'+' {
                    index += 1;
                }
                break;
            }
            break;
        }
        let token = &text[start..index];
        if keep_term(token) {
            terms.push(token.to_string());
        }
    }
    terms
}

fn keep_term(token: &str) -> bool {
    token.len() >= 2
        && token.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !is_stopword(token)
        && !is_hash_junk(token)
}

pub(crate) fn is_hash_junk(token: &str) -> bool {
    token
        .split(|ch: char| matches!(ch, '-' | '_' | '.' | '+'))
        .any(is_long_hex)
}

fn is_long_hex(part: &str) -> bool {
    part.len() >= 32 && part.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_stopword(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "a" | "about"
            | "after"
            | "all"
            | "also"
            | "am"
            | "an"
            | "and"
            | "any"
            | "are"
            | "as"
            | "at"
            | "be"
            | "been"
            | "before"
            | "being"
            | "between"
            | "but"
            | "by"
            | "can"
            | "did"
            | "do"
            | "does"
            | "down"
            | "during"
            | "file"
            | "files"
            | "for"
            | "from"
            | "had"
            | "has"
            | "have"
            | "he"
            | "her"
            | "here"
            | "his"
            | "how"
            | "if"
            | "in"
            | "into"
            | "is"
            | "it"
            | "its"
            | "just"
            | "markdown"
            | "md"
            | "note"
            | "notes"
            | "not"
            | "of"
            | "off"
            | "on"
            | "only"
            | "or"
            | "our"
            | "out"
            | "over"
            | "own"
            | "per"
            | "same"
            | "she"
            | "so"
            | "some"
            | "such"
            | "than"
            | "that"
            | "the"
            | "their"
            | "them"
            | "then"
            | "there"
            | "these"
            | "they"
            | "this"
            | "those"
            | "through"
            | "to"
            | "too"
            | "txt"
            | "under"
            | "up"
            | "use"
            | "used"
            | "using"
            | "very"
            | "via"
            | "was"
            | "we"
            | "were"
            | "what"
            | "when"
            | "where"
            | "which"
            | "who"
            | "will"
            | "with"
            | "within"
            | "without"
            | "you"
            | "your"
    )
}
