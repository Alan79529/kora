//! Token-budgeted domain glossary for local `whisper-cs-asr` prompts.

use std::collections::{HashMap, HashSet};

use chrono::{Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::graph::{extract_entities, normalize_entity_name};
use crate::tokenizer::estimate_tokens;
use crate::KoraResult;

/// Recommended Whisper `initial_prompt` budget.
pub const DEFAULT_GLOSSARY_TOKENS: usize = 200;
const MAX_GLOSSARY_TOKENS: usize = 220;
const MAX_HOTWORDS: usize = 20;
const PINNED_BONUS: f64 = 100.0;
const SPACE_BONUS: f64 = 25.0;
const ACTIVE_NOTE_BONUS: f64 = 150.0;
const EXTRA_HOTWORD_BONUS: f64 = 80.0;
const RECENT_NOTE_BONUS: f64 = 40.0;

/// One ranked glossary term.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GlossaryEntry {
    pub term: String,
    pub score: f64,
    pub source_kind: String,
}

/// Comma-separated prompt plus the terms that fit the budget.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DomainGlossary {
    pub terms: Vec<GlossaryEntry>,
    pub prompt: String,
    #[serde(default)]
    pub hotwords: String,
    pub token_estimate: usize,
}

struct Accumulator {
    term: String,
    score: f64,
    source_kind: String,
    pinned_applied: bool,
    space_applied: bool,
    active_applied: bool,
    recent_applied: bool,
    extra_applied: bool,
}

/// Rank technical terms and pack a Whisper prompt inside `budget_tokens`.
/// `0` selects the default budget of 200.
pub fn export_domain_glossary(
    conn: &Connection,
    space: Option<&str>,
    budget_tokens: usize,
) -> KoraResult<DomainGlossary> {
    export_domain_glossary_for_context(conn, space, None, &[], budget_tokens)
}

/// Context-aware dual-channel glossary for the active note, space, and extra hotwords.
pub fn export_domain_glossary_for_context(
    conn: &Connection,
    space: Option<&str>,
    active_doc_id: Option<&str>,
    extra_hotwords: &[String],
    budget_tokens: usize,
) -> KoraResult<DomainGlossary> {
    let budget = resolve_glossary_budget(budget_tokens);
    let mut terms = HashMap::<String, Accumulator>::new();
    load_entities(conn, space, &mut terms)?;
    apply_memories(conn, space, &mut terms)?;
    apply_recent_notes(conn, &mut terms)?;
    apply_active_note(conn, active_doc_id, &mut terms)?;
    apply_extra_hotwords(extra_hotwords, &mut terms);
    let mut ranked: Vec<Accumulator> = terms.into_values().collect();
    ranked.sort_by(|left, right| {
        right.score.total_cmp(&left.score).then_with(|| {
            left.term
                .to_ascii_lowercase()
                .cmp(&right.term.to_ascii_lowercase())
        })
    });
    Ok(pack_prompt(ranked, budget))
}

fn resolve_glossary_budget(budget_tokens: usize) -> usize {
    let budget = if budget_tokens == 0 {
        DEFAULT_GLOSSARY_TOKENS
    } else {
        budget_tokens
    };
    budget.min(MAX_GLOSSARY_TOKENS)
}

fn mention_score(mention_count: i64) -> f64 {
    10.0 * (1.0 + mention_count.max(0) as f64).ln()
}

fn load_entities(
    conn: &Connection,
    space: Option<&str>,
    terms: &mut HashMap<String, Accumulator>,
) -> KoraResult<()> {
    let space_norms = space_entity_norms(conn, space)?;
    let mut stmt = conn.prepare(
        "SELECT name, norm_name, kind, mention_count
         FROM entities
         WHERE kind IN ('term', 'wikilink', 'tag')",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (name, norm, kind, mention_count) = row?;
        let mut score = mention_score(mention_count);
        let space_applied = space_norms.contains(&norm);
        if space_applied {
            score += SPACE_BONUS;
        }
        terms.insert(
            norm,
            Accumulator {
                term: name,
                score,
                source_kind: kind,
                pinned_applied: false,
                space_applied,
                active_applied: false,
                recent_applied: false,
                extra_applied: false,
            },
        );
    }
    Ok(())
}

fn space_entity_norms(conn: &Connection, space: Option<&str>) -> KoraResult<HashSet<String>> {
    let Some(space) = space else {
        return Ok(HashSet::new());
    };
    let mut stmt = conn.prepare(
        "SELECT e.norm_name
         FROM documents d
         JOIN entity_mentions m
           ON m.target_kind = 'doc' AND m.target_id = d.id
         JOIN entities e ON e.id = m.entity_id
         WHERE d.space = ?1 AND e.kind IN ('term', 'wikilink', 'tag')
         UNION ALL
         SELECT e.norm_name
         FROM memories mem
         JOIN entity_mentions m
           ON m.target_kind = 'memory' AND m.target_id = mem.id
         JOIN entities e ON e.id = m.entity_id
         WHERE mem.space = ?1 AND e.kind IN ('term', 'wikilink', 'tag')",
    )?;
    let rows = stmt.query_map(params![space], |row| row.get(0))?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(Into::into)
}

fn apply_memories(
    conn: &Connection,
    space: Option<&str>,
    terms: &mut HashMap<String, Accumulator>,
) -> KoraResult<()> {
    let mut stmt = conn.prepare(
        "SELECT text, space, pinned
         FROM memories
         WHERE status = 'active'
         ORDER BY pinned DESC, updated_at DESC, id ASC
         LIMIT 10000",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)? != 0,
        ))
    })?;
    for row in rows {
        let (text, mem_space, pinned) = row?;
        let in_space = space.is_some_and(|value| mem_space == value);
        for (name, kind) in extract_entities(&text, &[], &[]) {
            if kind != "term" && kind != "wikilink" && kind != "tag" {
                continue;
            }
            let norm = normalize_entity_name(&name);
            if norm.is_empty() || name.contains(',') {
                continue;
            }
            let entry = terms.entry(norm).or_insert_with(|| Accumulator {
                term: name.clone(),
                score: mention_score(1),
                source_kind: "memory".to_string(),
                pinned_applied: false,
                space_applied: false,
                active_applied: false,
                recent_applied: false,
                extra_applied: false,
            });
            if pinned && !entry.pinned_applied {
                entry.score += PINNED_BONUS;
                entry.pinned_applied = true;
            }
            if in_space && !entry.space_applied {
                entry.score += SPACE_BONUS;
                entry.space_applied = true;
            }
            if uppercase_count(&name) > uppercase_count(&entry.term) {
                entry.term = name;
            }
        }
    }
    Ok(())
}

fn apply_recent_notes(
    conn: &Connection,
    terms: &mut HashMap<String, Accumulator>,
) -> KoraResult<()> {
    let cutoff = (Utc::now() - Duration::days(7)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut stmt = conn.prepare(
        "SELECT e.norm_name, e.name
         FROM documents d
         JOIN entity_mentions m
           ON m.target_kind = 'doc' AND m.target_id = d.id
         JOIN entities e ON e.id = m.entity_id
         WHERE d.updated_at >= ?1 AND e.kind IN ('term', 'wikilink', 'tag')",
    )?;
    let rows = stmt.query_map(params![cutoff], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (norm, name) = row?;
        bump_named(
            terms,
            &norm,
            &name,
            RECENT_NOTE_BONUS,
            BonusKind::Recent,
            "note",
        );
    }
    Ok(())
}

fn apply_active_note(
    conn: &Connection,
    active_doc_id: Option<&str>,
    terms: &mut HashMap<String, Accumulator>,
) -> KoraResult<()> {
    let Some(doc_id) = active_doc_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    let title: Option<String> = conn
        .query_row(
            "SELECT title FROM documents WHERE id = ?1",
            [doc_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(title) = title {
        for (name, kind) in extract_entities(&title, &[], &[]) {
            if kind != "term" && kind != "wikilink" && kind != "tag" {
                continue;
            }
            let norm = normalize_entity_name(&name);
            bump_named(
                terms,
                &norm,
                &name,
                ACTIVE_NOTE_BONUS,
                BonusKind::Active,
                "note",
            );
        }
        let title_norm = normalize_entity_name(&title);
        if !title_norm.is_empty() {
            bump_named(
                terms,
                &title_norm,
                title.trim(),
                ACTIVE_NOTE_BONUS,
                BonusKind::Active,
                "note",
            );
        }
    }
    let mut stmt = conn.prepare(
        "SELECT e.norm_name, e.name
         FROM entity_mentions m
         JOIN entities e ON e.id = m.entity_id
         WHERE m.target_kind = 'doc' AND m.target_id = ?1
           AND e.kind IN ('term', 'wikilink', 'tag')",
    )?;
    let rows = stmt.query_map(params![doc_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (norm, name) = row?;
        bump_named(
            terms,
            &norm,
            &name,
            ACTIVE_NOTE_BONUS,
            BonusKind::Active,
            "note",
        );
    }
    Ok(())
}

fn apply_extra_hotwords(extra_hotwords: &[String], terms: &mut HashMap<String, Accumulator>) {
    for word in extra_hotwords {
        let name = word.trim();
        if name.is_empty() {
            continue;
        }
        let norm = normalize_entity_name(name);
        bump_named(
            terms,
            &norm,
            name,
            EXTRA_HOTWORD_BONUS,
            BonusKind::Extra,
            "hotword",
        );
    }
}

enum BonusKind {
    Active,
    Recent,
    Extra,
}

fn bump_named(
    terms: &mut HashMap<String, Accumulator>,
    norm: &str,
    name: &str,
    bonus: f64,
    kind: BonusKind,
    source_kind: &str,
) {
    if norm.is_empty() || name.contains(',') {
        return;
    }
    let entry = terms
        .entry(norm.to_string())
        .or_insert_with(|| Accumulator {
            term: name.to_string(),
            score: mention_score(1),
            source_kind: source_kind.to_string(),
            pinned_applied: false,
            space_applied: false,
            active_applied: false,
            recent_applied: false,
            extra_applied: false,
        });
    let already = match kind {
        BonusKind::Active => entry.active_applied,
        BonusKind::Recent => entry.recent_applied,
        BonusKind::Extra => entry.extra_applied,
    };
    if already {
        return;
    }
    entry.score += bonus;
    match kind {
        BonusKind::Active => entry.active_applied = true,
        BonusKind::Recent => entry.recent_applied = true,
        BonusKind::Extra => entry.extra_applied = true,
    }
    if uppercase_count(name) > uppercase_count(&entry.term) {
        entry.term = name.to_string();
    }
}

fn pack_prompt(ranked: Vec<Accumulator>, budget: usize) -> DomainGlossary {
    let hotwords = pack_hotwords(&ranked);
    let mut kept = Vec::new();
    let mut prompt = String::new();
    for entry in ranked {
        if entry.term.trim().is_empty() {
            continue;
        }
        let candidate = if prompt.is_empty() {
            entry.term.clone()
        } else {
            format!("{prompt}, {}", entry.term)
        };
        if estimate_tokens(&candidate) > budget {
            continue;
        }
        prompt = candidate;
        kept.push(GlossaryEntry {
            term: entry.term,
            score: entry.score,
            source_kind: entry.source_kind,
        });
    }
    DomainGlossary {
        token_estimate: estimate_tokens(&prompt),
        terms: kept,
        prompt,
        hotwords,
    }
}

fn pack_hotwords(ranked: &[Accumulator]) -> String {
    let mut kept = Vec::new();
    let mut seen = HashSet::new();
    for entry in ranked {
        if kept.len() >= MAX_HOTWORDS {
            break;
        }
        if !is_hotword_term(&entry.term) {
            continue;
        }
        if seen.insert(entry.term.to_ascii_lowercase()) {
            kept.push(entry.term.clone());
        }
    }
    kept.join(" ")
}

fn is_hotword_term(term: &str) -> bool {
    let len = term.chars().count();
    if !(2..=28).contains(&len) {
        return false;
    }
    if term.chars().any(char::is_whitespace) {
        return false;
    }
    if !term.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return false;
    }
    term.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '+'))
}

fn uppercase_count(name: &str) -> usize {
    name.chars().filter(|ch| ch.is_uppercase()).count()
}
