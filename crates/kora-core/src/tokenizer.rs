/// True for CJK unified ideographs, including the common extension blocks.
pub fn is_cjk_han(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2A6DF}'
            | '\u{2A700}'..='\u{2B73F}'
            | '\u{2B740}'..='\u{2B81F}'
            | '\u{2B820}'..='\u{2CEAF}'
    )
}

/// CJK bigrams plus lowercased ASCII technical tokens and their hyphen/underscore parts.
pub fn tokenize_for_fts(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if is_cjk_han(ch) {
            let start = index;
            index += 1;
            while index < chars.len() && is_cjk_han(chars[index]) {
                index += 1;
            }
            push_cjk_tokens(&mut tokens, &chars[start..index]);
        } else if is_ascii_token_char(ch) {
            let start = index;
            index += 1;
            while index < chars.len() && is_ascii_token_char(chars[index]) {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            push_ascii_token(&mut tokens, &raw);
        } else {
            index += 1;
        }
    }
    tokens.join(" ")
}

/// Quote tokenizer output into an FTS5 `OR` query. Special characters never reach the parser raw.
pub fn build_fts_query(raw_query: &str) -> String {
    let tokenized = tokenize_for_fts(raw_query);
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    for token in tokenized.split_whitespace() {
        let Some(quoted) = quote_fts_term(token) else {
            continue;
        };
        if seen.insert(quoted.clone()) {
            terms.push(quoted);
        }
        if terms.len() == 64 {
            break;
        }
    }
    terms.join(" OR ")
}

/// About one token per CJK character and 1.3 tokens per ASCII word.
pub fn estimate_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut words = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if is_cjk_han(ch) {
            cjk += 1;
            in_word = false;
        } else if ch.is_ascii_alphanumeric() {
            if !in_word {
                words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    let ascii = (words as f64 * 1.3).round() as usize;
    cjk + ascii
}

fn is_ascii_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

fn push_cjk_tokens(tokens: &mut Vec<String>, run: &[char]) {
    if run.len() == 1 {
        tokens.push(run[0].to_string());
        return;
    }
    for pair in run.windows(2) {
        tokens.push(pair.iter().collect());
    }
}

fn push_ascii_token(tokens: &mut Vec<String>, raw: &str) {
    let lower = raw.to_ascii_lowercase();
    if !lower.chars().any(|ch| ch.is_ascii_alphanumeric()) {
        return;
    }
    tokens.push(lower.clone());
    if lower.contains('-') || lower.contains('_') {
        for part in lower.split(['-', '_']) {
            if !part.is_empty() && part != lower {
                tokens.push(part.to_string());
            }
        }
    }
}

fn quote_fts_term(token: &str) -> Option<String> {
    let mut clean = String::new();
    for ch in token.chars() {
        if matches!(ch, '"' | '*' | '(' | ')' | ':' | '^') {
            continue;
        }
        clean.push(ch);
    }
    if !clean
        .chars()
        .any(|ch| ch.is_ascii_alphanumeric() || is_cjk_han(ch))
    {
        return None;
    }
    Some(format!("\"{clean}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_bigrams_and_ascii_parts() {
        assert_eq!(tokenize_for_fts("无人机轨迹"), "无人 人机 机轨 轨迹");
        assert_eq!(tokenize_for_fts("力"), "力");
        let mixed = tokenize_for_fts("无人机轨迹 MAPPO");
        assert!(mixed.split_whitespace().any(|token| token == "无人"));
        assert!(mixed.split_whitespace().any(|token| token == "轨迹"));
        assert!(mixed.split_whitespace().any(|token| token == "mappo"));
        let technical = tokenize_for_fts("dsh-pkb sqlite-vec multi-uav bf16 v3-turbo");
        for expected in [
            "dsh-pkb",
            "dsh",
            "pkb",
            "sqlite-vec",
            "sqlite",
            "vec",
            "multi-uav",
            "multi",
            "uav",
            "bf16",
            "v3-turbo",
            "v3",
            "turbo",
        ] {
            assert!(
                technical.split_whitespace().any(|token| token == expected),
                "missing {expected} in {technical}"
            );
        }
    }

    #[test]
    fn fts_query_strips_specials() {
        let query = build_fts_query("C++ (v2): *foo-bar*");
        assert!(query.contains("\"v2\""));
        assert!(query.contains("\"foo-bar\"") || query.contains("\"foo\""));
        assert!(query.contains("\"foo\""));
        assert!(query.contains("\"bar\""));
        assert!(!query.contains('*'));
        assert!(!query.contains('('));
        assert!(!query.contains(')'));
        assert!(!query.contains(':'));
        assert!(!query.contains('^'));
        assert_eq!(query.chars().filter(|ch| *ch == '"').count() % 2, 0);
        assert!(build_fts_query("***((()))").is_empty());
        let cjk = build_fts_query("无人机轨迹优化 MAPPO");
        assert!(cjk.contains("\"无人\""));
        assert!(cjk.contains("\"mappo\""));
        assert!(cjk.contains(" OR "));
    }

    #[test]
    fn token_estimate_mixes_cjk_and_ascii() {
        assert_eq!(estimate_tokens("无人机"), 3);
        assert_eq!(estimate_tokens("hello"), 1);
        assert_eq!(estimate_tokens("hello world"), 3);
        assert_eq!(estimate_tokens("无人机 MAPPO"), 4);
        assert_eq!(estimate_tokens(""), 0);
    }
}
