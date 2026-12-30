use crate::tokenizer::is_cjk_han;
use crate::{KoraError, KoraResult};

/// YAML-like frontmatter written above a note body.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NoteFrontMatter {
    pub id: String,
    pub title: String,
    pub space: String,
    pub tags: Vec<String>,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

/// `[[Target]]` and `[[Target|Alias]]` link targets, in first-seen order.
pub fn extract_wikilinks(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mut links = Vec::new();
    let mut index = 0;
    while index + 1 < chars.len() {
        if chars[index] == '[' && chars[index + 1] == '[' {
            let start = index + 2;
            let mut end = start;
            while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                end += 1;
            }
            if end + 1 >= chars.len() {
                break;
            }
            let inner: String = chars[start..end].iter().collect();
            let target = inner.split('|').next().unwrap_or("").trim();
            if !target.is_empty() {
                push_unique(&mut links, target);
            }
            index = end + 2;
        } else {
            index += 1;
        }
    }
    links
}

/// Inline `#tags`, ignoring Markdown headings, fenced code, and URL fragments.
pub fn extract_inline_tags(body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut in_fence = false;
    for line in body.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        if content.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || parse_atx_heading(content).is_some() {
            continue;
        }
        collect_tags(content, &mut tags);
    }
    tags
}

pub fn render_note_markdown(meta: &NoteFrontMatter, body: &str) -> String {
    let tags = serde_json::to_string(&meta.tags).unwrap_or_else(|_| "[]".to_string());
    let mut out = String::new();
    out.push_str("---\n");
    push_field(&mut out, "id", &meta.id);
    push_field(&mut out, "title", &meta.title);
    push_field(&mut out, "space", &meta.space);
    out.push_str("tags: ");
    out.push_str(&tags);
    out.push('\n');
    push_field(&mut out, "source", &meta.source);
    push_field(&mut out, "created_at", &meta.created_at);
    push_field(&mut out, "updated_at", &meta.updated_at);
    out.push_str("---\n");
    out.push_str(body);
    out
}

pub fn parse_note_markdown(text: &str) -> KoraResult<(NoteFrontMatter, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return Err(KoraError::invalid("missing frontmatter"));
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return Err(KoraError::invalid("missing frontmatter"));
    }
    let mut front_lines = Vec::new();
    let mut body = String::new();
    let mut closed = false;
    for line in lines {
        if !closed && line.trim_end_matches(['\r', '\n']) == "---" {
            closed = true;
            continue;
        }
        if closed {
            body.push_str(line);
        } else {
            front_lines.push(line.to_string());
        }
    }
    if !closed {
        return Err(KoraError::invalid("unterminated frontmatter"));
    }
    Ok((parse_front_lines(&front_lines), body))
}

pub(super) fn merge_tags(explicit: &[String], body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tag in explicit.iter().chain(extract_inline_tags(body).iter()) {
        let tag = tag.trim().trim_start_matches('#').trim();
        if tag.is_empty() || tag.chars().any(char::is_whitespace) || tag.chars().count() > 64 {
            continue;
        }
        push_unique(&mut tags, tag);
        if tags.len() == 64 {
            break;
        }
    }
    tags
}

pub(super) fn parse_scalar(value: &str) -> String {
    if let Some(parsed) = value.strip_prefix('"') {
        serde_json::from_str(value).unwrap_or_else(|_| parsed.trim_end_matches('"').to_string())
    } else {
        value.to_string()
    }
}

pub(super) fn parse_tag_value(value: &str) -> Vec<String> {
    if value.starts_with('[') {
        serde_json::from_str(value).unwrap_or_default()
    } else if value.is_empty() {
        Vec::new()
    } else {
        value
            .split(',')
            .map(|part| part.trim().trim_matches('"').to_string())
            .filter(|part| !part.is_empty())
            .collect()
    }
}

pub(super) fn push_unique(out: &mut Vec<String>, value: &str) {
    if !out.iter().any(|existing| existing == value) {
        out.push(value.to_string());
    }
}

pub(super) fn parse_atx_heading_level(line: &str) -> Option<(usize, String)> {
    let mut rest = line;
    let mut skipped = 0;
    while rest.starts_with(' ') && skipped < 3 {
        rest = &rest[1..];
        skipped += 1;
    }
    let hashes = rest.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &rest[hashes..];
    if after.is_empty() || !(after.starts_with(' ') || after.starts_with('\t')) {
        return None;
    }
    let title = after.trim().trim_end_matches('#').trim();
    Some((hashes, title.to_string()))
}

fn parse_atx_heading(line: &str) -> Option<String> {
    parse_atx_heading_level(line).map(|(_, title)| title)
}

fn push_field(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(": ");
    out.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string()));
    out.push('\n');
}

fn parse_front_lines(lines: &[String]) -> NoteFrontMatter {
    let mut meta = NoteFrontMatter {
        id: String::new(),
        title: String::new(),
        space: String::new(),
        tags: Vec::new(),
        source: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    for line in lines {
        let line = line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "id" => meta.id = parse_scalar(value),
            "title" => meta.title = parse_scalar(value),
            "space" => meta.space = parse_scalar(value),
            "source" => meta.source = parse_scalar(value),
            "created_at" => meta.created_at = parse_scalar(value),
            "updated_at" => meta.updated_at = parse_scalar(value),
            "tags" => meta.tags = parse_tag_value(value),
            _ => {}
        }
    }
    meta
}

fn collect_tags(line: &str, tags: &mut Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '#' {
            let boundary = index == 0 || chars[index - 1].is_whitespace();
            if boundary {
                let tag = read_tag(&chars[index + 1..]);
                if !tag.is_empty() {
                    push_unique(tags, &tag);
                    index += 1 + tag.chars().count();
                    continue;
                }
            }
        }
        index += 1;
    }
}

fn read_tag(chars: &[char]) -> String {
    let mut tag = String::new();
    for ch in chars {
        if ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_' || *ch == '/' || is_cjk_han(*ch) {
            tag.push(*ch);
        } else {
            break;
        }
    }
    tag
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_roundtrip_preserves_body() {
        let meta = NoteFrontMatter {
            id: "doc_ab12cd34".to_string(),
            title: "Hello: 无人机".to_string(),
            space: "uav-mec-rl".to_string(),
            tags: vec!["mappo".to_string()],
            source: "human".to_string(),
            created_at: "2026-12-13T00:00:00Z".to_string(),
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        };
        let body = "  line\n\n[[Target Note]] and [[Target|Alias]]\n#uav-mec-rl\n";
        let rendered = render_note_markdown(&meta, body);
        let (parsed, parsed_body) = parse_note_markdown(&rendered).unwrap();
        assert_eq!(parsed, meta);
        assert_eq!(parsed_body, body);
    }

    #[test]
    fn wikilinks_and_tags_skip_headings_and_urls() {
        let body = "# heading\n\nSee [[Target Note]] and [[Target|Alias]].\nUse #uav-mec-rl in https://example.com/a#frag\n";
        assert_eq!(
            extract_wikilinks(body),
            vec!["Target Note".to_string(), "Target".to_string()]
        );
        assert_eq!(extract_inline_tags(body), vec!["uav-mec-rl".to_string()]);
    }
}
