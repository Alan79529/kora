use std::collections::HashMap;

use crate::tokenizer::is_cjk_han;
use crate::vault::{extract_inline_tags, extract_wikilinks};

const STOPWORDS: &[&str] = &[
    "a", "about", "above", "across", "after", "again", "all", "also", "among", "an", "and", "any",
    "are", "as", "at", "be", "been", "before", "below", "between", "both", "but", "by", "can",
    "could", "did", "do", "does", "done", "during", "each", "few", "for", "from", "had", "has",
    "have", "here", "how", "if", "in", "into", "is", "it", "its", "just", "made", "make", "may",
    "might", "more", "most", "must", "new", "no", "not", "now", "of", "off", "old", "on", "once",
    "only", "or", "other", "our", "out", "over", "per", "please", "same", "see", "should", "since",
    "so", "some", "such", "than", "that", "the", "their", "them", "then", "there", "these", "they",
    "this", "those", "through", "to", "too", "under", "until", "up", "use", "used", "using",
    "very", "via", "was", "we", "were", "what", "when", "where", "which", "while", "who", "whom",
    "why", "will", "with", "within", "without", "would", "you", "your",
];

const NOISE_STOPWORDS: &[&str] = &[
    "alpine",
    "args",
    "async",
    "await",
    "base",
    "bash",
    "bat",
    "bin",
    "branch",
    "celery",
    "check",
    "class",
    "client",
    "code",
    "conf",
    "config",
    "const",
    "control",
    "css",
    "ctrl",
    "data",
    "date",
    "db",
    "debug",
    "default",
    "delete",
    "deploy",
    "desktop",
    "developer",
    "docs",
    "draft",
    "edge",
    "entry",
    "env",
    "error",
    "export",
    "extractor",
    "false",
    "file",
    "files",
    "final",
    "fixme",
    "folders",
    "func",
    "functions",
    "get",
    "html",
    "http",
    "https",
    "id",
    "impl",
    "import",
    "info",
    "init",
    "item",
    "json",
    "lib",
    "list",
    "main",
    "manager",
    "mod",
    "module",
    "na",
    "name",
    "node",
    "none",
    "notes",
    "null",
    "number",
    "object",
    "ok",
    "option",
    "parser",
    "path",
    "pkg",
    "post",
    "private",
    "proc",
    "public",
    "put",
    "query",
    "redis",
    "result",
    "return",
    "router",
    "run",
    "server",
    "service",
    "session",
    "sop",
    "spec",
    "src",
    "static",
    "status",
    "string",
    "struct",
    "temp",
    "test",
    "tests",
    "text",
    "time",
    "tmp",
    "todo",
    "toml",
    "true",
    "type",
    "uri",
    "url",
    "user",
    "util",
    "v1",
    "v2",
    "v3",
    "warn",
    "xml",
    "xx",
    "yaml",
];

const PRESERVE_TERMS: &[&str] = &[
    "agent",
    "aoi",
    "api",
    "bm25",
    "cli",
    "cuda",
    "cursor",
    "docker",
    "dpo",
    "gpu",
    "graph",
    "grpo",
    "kora",
    "kubernetes",
    "llm",
    "lora",
    "mappo",
    "matd3",
    "mcp",
    "mec",
    "memory",
    "multi-uav",
    "onnx",
    "pytorch",
    "qwen",
    "rag",
    "rrf",
    "rtx",
    "rust",
    "sdk",
    "sft",
    "sqlite",
    "tauri",
    "transformer",
    "whisper",
];

struct Candidate {
    name: String,
    kind: &'static str,
    rank: u8,
    index: usize,
}

/// Extract wikilinks, tags, technical terms, and short CJK spans.
pub fn extract_entities(
    text: &str,
    tags: &[String],
    wikilinks: &[String],
) -> Vec<(String, String)> {
    let mut found: HashMap<String, Candidate> = HashMap::new();
    let mut next_index = 0usize;
    let prose = strip_non_prose(text);
    let link_source = strip_inline_code(&strip_yaml_and_fences(text));
    scan_terms(&prose, &mut found, &mut next_index);
    scan_cjk(&prose, &mut found, &mut next_index);
    for tag in tags {
        consider(
            &mut found,
            tag_name(tag),
            "tag",
            1,
            next_index,
            &mut next_index,
        );
    }
    for tag in extract_inline_tags(&link_source) {
        consider(&mut found, &tag, "tag", 1, next_index, &mut next_index);
    }
    for link in wikilinks {
        consider(
            &mut found,
            link.trim(),
            "wikilink",
            0,
            next_index,
            &mut next_index,
        );
    }
    for link in extract_wikilinks(&link_source) {
        consider(
            &mut found,
            &link,
            "wikilink",
            0,
            next_index,
            &mut next_index,
        );
    }
    let mut items: Vec<Candidate> = found.into_values().collect();
    items.sort_by(|left, right| {
        left.rank
            .cmp(&right.rank)
            .then(left.index.cmp(&right.index))
            .then(left.name.cmp(&right.name))
    });
    items
        .into_iter()
        .map(|item| (item.name, item.kind.to_string()))
        .collect()
}

pub(crate) fn normalize_entity_name(name: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in name.trim().chars() {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.extend(ch.to_lowercase());
    }
    out
}

fn scan_terms(text: &str, found: &mut HashMap<String, Candidate>, next_index: &mut usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_token_char(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_token_char(chars[index]) {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            let trimmed = raw.trim_matches(|ch| ch == '-' || ch == '_');
            if let Some(rank) = term_rank(trimmed) {
                consider(found, trimmed, "term", rank, *next_index, next_index);
            }
        } else {
            index += 1;
        }
    }
}

fn scan_cjk(text: &str, found: &mut HashMap<String, Candidate>, next_index: &mut usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_cjk_han(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_cjk_han(chars[index]) {
                index += 1;
            }
            let trimmed = trim_particles(&chars[start..index]);
            if (2..=8).contains(&trimmed.len()) {
                let name: String = trimmed.iter().collect();
                consider(found, &name, "term", 4, *next_index, next_index);
            }
        } else {
            index += 1;
        }
    }
}

fn consider(
    found: &mut HashMap<String, Candidate>,
    name: &str,
    kind: &'static str,
    rank: u8,
    index: usize,
    next_index: &mut usize,
) {
    let display = name.trim();
    if display.is_empty() || display.chars().count() > 80 {
        return;
    }
    let norm = normalize_entity_name(display);
    if norm.is_empty() {
        return;
    }
    *next_index = next_index.saturating_add(1);
    match found.get_mut(&norm) {
        Some(existing) if rank < existing.rank => {
            existing.kind = kind;
            existing.rank = rank;
            existing.name = prefer_name(&existing.name, display);
        }
        Some(existing) => {
            existing.name = prefer_name(&existing.name, display);
        }
        None => {
            found.insert(
                norm,
                Candidate {
                    name: display.to_string(),
                    kind,
                    rank,
                    index,
                },
            );
        }
    }
}

fn term_rank(token: &str) -> Option<u8> {
    if token.is_empty() || token.chars().count() > 64 {
        return None;
    }
    let lower = token.to_ascii_lowercase();
    let preserved = is_preserved(&lower);
    if !preserved && is_noisy_term(token, &lower) {
        return None;
    }
    if (is_stopword(&lower) || is_noise_stopword(&lower)) && !preserved {
        return None;
    }
    if !token.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    if token.contains('-') || token.contains('_') {
        let parts: Vec<&str> = token
            .split(['-', '_'])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() < 2 {
            return None;
        }
        if parts.iter().all(|part| {
            is_stopword(&part.to_ascii_lowercase()) || is_noise_stopword(&part.to_ascii_lowercase())
        }) && !preserved
        {
            return None;
        }
        let alnum = token
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .count();
        return (alnum >= 3).then_some(2);
    }
    let chars: Vec<char> = token.chars().collect();
    if chars.len() < 2 {
        return None;
    }
    let has_upper = chars.iter().any(|ch| ch.is_ascii_uppercase());
    let has_lower = chars.iter().any(|ch| ch.is_ascii_lowercase());
    let has_digit = chars.iter().any(|ch| ch.is_ascii_digit());
    let all_upperish = chars
        .iter()
        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit());
    let internal_cap = chars
        .windows(2)
        .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase());
    if all_upperish && has_upper {
        return Some(2);
    }
    if internal_cap || (has_upper && has_lower && has_digit) {
        return Some(2);
    }
    if chars[0].is_ascii_uppercase()
        && chars[1..].iter().all(|ch| ch.is_ascii_lowercase())
        && chars.len() >= 4
    {
        return Some(3);
    }
    if preserved {
        return Some(2);
    }
    None
}

pub(super) fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

pub(super) fn is_noise_stopword(word: &str) -> bool {
    NOISE_STOPWORDS.binary_search(&word).is_ok()
}

fn is_preserved(word: &str) -> bool {
    PRESERVE_TERMS.binary_search(&word).is_ok()
}

fn is_noisy_term(token: &str, lower: &str) -> bool {
    if is_preserved(lower) {
        return false;
    }
    let mut chars = token.chars();
    if chars.next().is_some_and(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if token.contains('_') {
        return true;
    }
    token.chars().filter(|ch| *ch == '-').count() >= 2
}

/// Drop YAML, fenced/inline code, URLs, file paths, and markdown-link URLs.
pub fn strip_non_prose(text: &str) -> String {
    strip_inline_code_urls_paths_and_md_links(&strip_yaml_and_fences(text))
}

fn strip_yaml_and_fences(text: &str) -> String {
    strip_fenced_code(strip_leading_frontmatter(text))
}

fn strip_leading_frontmatter(text: &str) -> &str {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return text;
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return text;
    }
    let mut consumed = first.len();
    for line in lines {
        consumed += line.len();
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return text.get(consumed..).unwrap_or("");
        }
    }
    text
}

pub(super) fn strip_fenced_code(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    let mut at_line_start = true;
    while index < chars.len() {
        if at_line_start {
            let mut cursor = index;
            let mut indent = 0;
            while cursor < chars.len() && chars[cursor] == ' ' && indent < 3 {
                cursor += 1;
                indent += 1;
            }
            if let Some(fence_char) = chars
                .get(cursor)
                .copied()
                .filter(|ch| *ch == '`' || *ch == '~')
            {
                let mut fence_end = cursor;
                while fence_end < chars.len() && chars[fence_end] == fence_char {
                    fence_end += 1;
                }
                if fence_end - cursor >= 3 {
                    let mut scan = fence_end;
                    while scan < chars.len() && chars[scan] != '\n' {
                        scan += 1;
                    }
                    if scan < chars.len() {
                        scan += 1;
                    }
                    index = skip_closing_fence(&chars, scan, fence_char);
                    at_line_start = true;
                    out.push('\n');
                    continue;
                }
            }
        }
        let ch = chars[index];
        out.push(ch);
        at_line_start = ch == '\n';
        index += 1;
    }
    out
}

fn skip_closing_fence(chars: &[char], mut index: usize, fence_char: char) -> usize {
    let mut at_line_start = true;
    while index < chars.len() {
        if at_line_start {
            let mut cursor = index;
            let mut indent = 0;
            while cursor < chars.len() && chars[cursor] == ' ' && indent < 3 {
                cursor += 1;
                indent += 1;
            }
            let mut fence_end = cursor;
            while fence_end < chars.len() && chars[fence_end] == fence_char {
                fence_end += 1;
            }
            if fence_end - cursor >= 3 {
                let mut rest = fence_end;
                while rest < chars.len() && chars[rest] != '\n' {
                    if !chars[rest].is_whitespace() {
                        break;
                    }
                    rest += 1;
                }
                if rest >= chars.len() || chars[rest] == '\n' || rest == fence_end {
                    while rest < chars.len() && chars[rest] != '\n' {
                        rest += 1;
                    }
                    if rest < chars.len() {
                        rest += 1;
                    }
                    return rest;
                }
            }
        }
        at_line_start = chars[index] == '\n';
        index += 1;
    }
    chars.len()
}

pub(super) fn strip_inline_code(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '`' {
            index += 1;
            while index < chars.len() && chars[index] != '`' && chars[index] != '\n' {
                index += 1;
            }
            if index < chars.len() && chars[index] == '`' {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn strip_inline_code_urls_paths_and_md_links(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '[' && chars.get(index + 1) != Some(&'[') {
            if let Some((label, end)) = parse_markdown_link(&chars, index) {
                out.push_str(&label);
                index = end;
                continue;
            }
        }
        if chars[index] == '`' {
            index += 1;
            while index < chars.len() && chars[index] != '`' && chars[index] != '\n' {
                index += 1;
            }
            if index < chars.len() && chars[index] == '`' {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        if starts_with_ci(&chars, index, "https://") || starts_with_ci(&chars, index, "http://") {
            while index < chars.len() && !chars[index].is_whitespace() {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        if is_path_token_start(&chars, index) {
            let end = token_end(&chars, index);
            let token: String = chars[index..end].iter().collect();
            if token.contains('/') || token.contains('\\') {
                index = end;
                out.push(' ');
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn parse_markdown_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    while index < chars.len() && chars[index] != ']' && chars[index] != '\n' {
        index += 1;
    }
    if index >= chars.len() || chars[index] != ']' {
        return None;
    }
    let label: String = chars[start + 1..index].iter().collect();
    index += 1;
    if chars.get(index) != Some(&'(') {
        return None;
    }
    index += 1;
    while index < chars.len() && chars[index] != ')' && chars[index] != '\n' {
        index += 1;
    }
    if index >= chars.len() || chars[index] != ')' {
        return None;
    }
    Some((label, index + 1))
}

fn starts_with_ci(chars: &[char], start: usize, prefix: &str) -> bool {
    let prefix: Vec<char> = prefix.chars().collect();
    if start + prefix.len() > chars.len() {
        return false;
    }
    chars[start..start + prefix.len()]
        .iter()
        .zip(prefix)
        .all(|(ch, expected)| ch.eq_ignore_ascii_case(&expected))
}

fn is_path_token_start(chars: &[char], index: usize) -> bool {
    !chars[index].is_whitespace()
        && (index == 0 || chars[index - 1].is_whitespace() || matches!(chars[index - 1], '(' | '['))
}

fn token_end(chars: &[char], start: usize) -> usize {
    let mut index = start;
    while index < chars.len() && !chars[index].is_whitespace() {
        index += 1;
    }
    index
}

fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

fn is_cjk_particle(ch: char) -> bool {
    matches!(
        ch,
        '的' | '了'
            | '和'
            | '与'
            | '在'
            | '是'
            | '为'
            | '及'
            | '或'
            | '等'
            | '中'
            | '对'
            | '将'
            | '把'
            | '被'
            | '从'
            | '到'
            | '以'
            | '而'
            | '但'
            | '并'
            | '其'
            | '这'
            | '那'
            | '就'
            | '也'
            | '都'
            | '还'
            | '很'
            | '更'
            | '最'
            | '个'
            | '之'
    )
}

fn trim_particles(run: &[char]) -> &[char] {
    let mut start = 0;
    let mut end = run.len();
    while start < end && is_cjk_particle(run[start]) {
        start += 1;
    }
    while end > start && is_cjk_particle(run[end - 1]) {
        end -= 1;
    }
    &run[start..end]
}

fn tag_name(tag: &str) -> &str {
    tag.trim().trim_start_matches('#')
}

pub(super) fn prefer_name(current: &str, incoming: &str) -> String {
    let incoming_caps = uppercase_count(incoming);
    let current_caps = uppercase_count(current);
    if incoming_caps > current_caps
        || (incoming_caps == current_caps && incoming.chars().count() > current.chars().count())
    {
        incoming.to_string()
    } else {
        current.to_string()
    }
}

fn uppercase_count(name: &str) -> usize {
    name.chars().filter(|ch| ch.is_uppercase()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_stay_sorted_for_binary_search() {
        let mut words = STOPWORDS.to_vec();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words, STOPWORDS);
        let mut noise = NOISE_STOPWORDS.to_vec();
        noise.sort_unstable();
        noise.dedup();
        assert_eq!(noise, NOISE_STOPWORDS);
        let mut preserve = PRESERVE_TERMS.to_vec();
        preserve.sort_unstable();
        preserve.dedup();
        assert_eq!(preserve, PRESERVE_TERMS);
    }

    #[test]
    fn strip_non_prose_drops_frontmatter_fences_inline_code_and_urls() {
        let text = "---\ntitle: Secret\n---\nHello `JSON_RULES` and https://example.com/foo\n```\n8-jdk-alpine MAPPO\n```\n~~~rust\nhuashan_deploy_folders\n~~~\nSee [Multi-UAV](https://papers.example/uav) plus crates/kora-core/src/graph.rs done.\n";
        let prose = strip_non_prose(text);
        assert!(!prose.contains("title:"), "{prose}");
        assert!(!prose.contains("JSON_RULES"), "{prose}");
        assert!(!prose.contains("https://"), "{prose}");
        assert!(!prose.contains("8-jdk-alpine"), "{prose}");
        assert!(!prose.contains("huashan_deploy_folders"), "{prose}");
        assert!(!prose.contains("crates/kora-core"), "{prose}");
        assert!(prose.contains("Hello"), "{prose}");
        assert!(prose.contains("Multi-UAV"), "{prose}");
        assert!(prose.contains("done."), "{prose}");
    }

    #[test]
    fn scan_terms_rejects_noise_and_keeps_domain_terms() {
        let extracted = extract_entities(
            "8-jdk-alpine huashan_deploy_folders 4-clips JSON_RULES session_id Multi-UAV MEC MAPPO GRPO SQLite",
            &[],
            &[],
        );
        let names: Vec<&str> = extracted.iter().map(|(name, _)| name.as_str()).collect();
        for banned in [
            "8-jdk-alpine",
            "huashan_deploy_folders",
            "4-clips",
            "JSON_RULES",
            "session_id",
        ] {
            assert!(
                !names.contains(&banned),
                "expected {banned} rejected, got {names:?}"
            );
        }
        for kept in ["Multi-UAV", "MEC", "MAPPO", "GRPO", "SQLite"] {
            assert!(
                names.contains(&kept),
                "expected {kept} preserved, got {names:?}"
            );
        }
        let from_inline = extract_entities("see `[[HiddenLink]]` and [[GRPO]]", &[], &[]);
        let inline_names: Vec<&str> = from_inline.iter().map(|(name, _)| name.as_str()).collect();
        assert!(
            !inline_names.contains(&"HiddenLink"),
            "inline-code wikilink leaked: {inline_names:?}"
        );
        assert!(inline_names.contains(&"GRPO"), "{inline_names:?}");
    }
}
