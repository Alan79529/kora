use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::vault::extract_wikilinks;
use crate::{KoraError, KoraResult};

use super::extract::{is_noise_stopword, is_stopword, strip_fenced_code, strip_inline_code};
use super::{normalize_entity_name, BacklinkRef, WikilinkSuggestion};

/// Notes that mention a wikilink matching this document's id or title.
pub fn get_backlinks(conn: &Connection, doc_id: &str) -> KoraResult<Vec<BacklinkRef>> {
    let title: Option<String> = conn
        .query_row(
            "SELECT title FROM documents WHERE id = ?1",
            [doc_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(title) = title else {
        return Err(KoraError::NotFound {
            id: doc_id.to_string(),
        });
    };
    let id_norm = normalize_entity_name(doc_id);
    let title_norm = normalize_entity_name(&title);
    let mut stmt = conn.prepare(
        "SELECT DISTINCT d.id, d.title, d.space, d.updated_at
         FROM documents d
         JOIN entity_mentions m
           ON m.target_kind = 'doc' AND m.target_id = d.id
         JOIN entities e ON e.id = m.entity_id
         WHERE d.id != ?1
           AND e.kind = 'wikilink'
           AND (e.norm_name = ?2 OR e.norm_name = ?3)
         ORDER BY d.updated_at DESC, d.title ASC, d.id ASC",
    )?;
    let rows = stmt.query_map(params![doc_id, id_norm, title_norm], |row| {
        Ok(BacklinkRef {
            doc_id: row.get(0)?,
            title: row.get(1)?,
            space: row.get(2)?,
        })
    })?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let item = row?;
        if seen.insert(item.doc_id.clone()) {
            out.push(item);
        }
    }
    Ok(out)
}

/// Suggest existing titles and high-signal terms that could become `[[wikilinks]]`.
pub fn suggest_wikilinks(
    conn: &Connection,
    doc_id: Option<&str>,
    body: &str,
    limit: usize,
) -> KoraResult<Vec<WikilinkSuggestion>> {
    let limit = if limit == 0 { 8 } else { limit };
    let prose = strip_for_wikilink_suggest(body);
    let existing: HashSet<String> = extract_wikilinks(body)
        .into_iter()
        .map(|link| link.to_lowercase())
        .collect();
    let mut candidates: HashMap<String, WikilinkCandidate> = HashMap::new();
    collect_title_candidates(conn, doc_id, &mut candidates)?;
    collect_entity_candidates(conn, &mut candidates)?;
    let mut ranked = Vec::new();
    for candidate in candidates.into_values() {
        if existing.contains(&candidate.term.to_lowercase()) {
            continue;
        }
        let occurrences = count_term_occurrences(&prose, &candidate.term);
        if occurrences == 0 {
            continue;
        }
        ranked.push(WikilinkSuggestion {
            term: candidate.term,
            target_doc_id: candidate.target_doc_id,
            occurrences,
        });
    }
    ranked.sort_by(|left, right| {
        right
            .target_doc_id
            .is_some()
            .cmp(&left.target_doc_id.is_some())
            .then_with(|| right.occurrences.cmp(&left.occurrences))
            .then_with(|| right.term.chars().count().cmp(&left.term.chars().count()))
            .then_with(|| left.term.to_lowercase().cmp(&right.term.to_lowercase()))
    });
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for item in ranked {
        if seen.insert(item.term.to_lowercase()) {
            deduped.push(item);
        }
        if deduped.len() == limit {
            break;
        }
    }
    Ok(deduped)
}

struct WikilinkCandidate {
    term: String,
    target_doc_id: Option<String>,
}

fn collect_title_candidates(
    conn: &Connection,
    doc_id: Option<&str>,
    candidates: &mut HashMap<String, WikilinkCandidate>,
) -> KoraResult<()> {
    let mut stmt = conn.prepare(
        "SELECT id, title FROM documents
         WHERE (?1 IS NULL OR id != ?1)
         ORDER BY updated_at DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![doc_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, title) = row?;
        let term = title.trim();
        let len = term.chars().count();
        if !(2..=60).contains(&len) {
            continue;
        }
        let key = term.to_lowercase();
        candidates.entry(key).or_insert(WikilinkCandidate {
            term: term.to_string(),
            target_doc_id: Some(id),
        });
    }
    Ok(())
}

fn collect_entity_candidates(
    conn: &Connection,
    candidates: &mut HashMap<String, WikilinkCandidate>,
) -> KoraResult<()> {
    let mut stmt = conn.prepare(
        "SELECT name, kind, mention_count FROM entities
         WHERE kind IN ('wikilink', 'term') AND mention_count >= 2",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (name, _kind, _mention_count) = row?;
        let term = name.trim();
        let len = term.chars().count();
        if !(2..=50).contains(&len) {
            continue;
        }
        let lower = term.to_lowercase();
        if is_stopword(&lower) || is_noise_stopword(&lower) {
            continue;
        }
        candidates.entry(lower).or_insert(WikilinkCandidate {
            term: term.to_string(),
            target_doc_id: None,
        });
    }
    Ok(())
}

fn strip_for_wikilink_suggest(body: &str) -> String {
    let without_links = strip_wikilink_spans(body);
    let without_code = strip_inline_code(&strip_fenced_code(&without_links));
    strip_http_urls(&without_code)
}

fn strip_wikilink_spans(body: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if index + 1 < chars.len() && chars[index] == '[' && chars[index + 1] == '[' {
            let mut end = index + 2;
            while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                end += 1;
            }
            if end + 1 < chars.len() {
                out.push(' ');
                index = end + 2;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn strip_http_urls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut index = 0;
    let bytes = text.as_bytes();
    while index < text.len() {
        let rest_lower = &lower[index..];
        let url_len = if rest_lower.starts_with("https://") {
            Some("https://".len())
        } else if rest_lower.starts_with("http://") {
            Some("http://".len())
        } else {
            None
        };
        if let Some(scheme_len) = url_len {
            let mut end = index + scheme_len;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            out.push(' ');
            index = end;
            continue;
        }
        let ch = text[index..].chars().next().unwrap_or('\0');
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn count_term_occurrences(prose: &str, term: &str) -> usize {
    if term.is_empty() || prose.is_empty() {
        return 0;
    }
    if term.is_ascii() {
        count_ascii_word_occurrences(prose, term)
    } else {
        count_substring_occurrences(prose, term)
    }
}

fn count_ascii_word_occurrences(prose: &str, term: &str) -> usize {
    let haystack: Vec<char> = prose.chars().collect();
    let needle: Vec<char> = term.chars().collect();
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let mut count = 0usize;
    let mut index = 0usize;
    while index + needle.len() <= haystack.len() {
        let matched = haystack[index..index + needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right));
        if matched {
            let before_ok = index == 0 || !haystack[index - 1].is_alphanumeric();
            let after = index + needle.len();
            let after_ok = after == haystack.len() || !haystack[after].is_alphanumeric();
            if before_ok && after_ok {
                count += 1;
                index = after;
                continue;
            }
        }
        index += 1;
    }
    count
}

fn count_substring_occurrences(prose: &str, term: &str) -> usize {
    let haystack = prose.to_lowercase();
    let needle = term.to_lowercase();
    if needle.is_empty() {
        return 0;
    }
    haystack.matches(&needle).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_wikilink_match_respects_word_boundaries() {
        assert_eq!(count_term_occurrences("main email domain", "AI"), 0);
        assert_eq!(count_term_occurrences("use AI for MAPPO", "AI"), 1);
        assert_eq!(count_term_occurrences("无人机轨迹规划", "轨迹"), 1);
    }
}
