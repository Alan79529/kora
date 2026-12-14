//! Token-budgeted domain glossary for local `whisper-cs-asr` prompts.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};

use crate::graph::{extract_entities, normalize_entity_name};
use crate::tokenizer::estimate_tokens;
use crate::KoraResult;

/// Recommended Whisper `initial_prompt` budget.
pub const DEFAULT_GLOSSARY_TOKENS: usize = 180;
const PINNED_BONUS: f64 = 100.0;
const SPACE_BONUS: f64 = 25.0;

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
    pub token_estimate: usize,
}

struct Accumulator {
    term: String,
    score: f64,
    source_kind: String,
    pinned_applied: bool,
    space_applied: bool,
}

/// Rank technical terms and pack a Whisper prompt inside `budget_tokens`.
/// `0` selects the default budget of 180.
pub fn export_domain_glossary(
    conn: &Connection,
    space: Option<&str>,
    budget_tokens: usize,
) -> KoraResult<DomainGlossary> {
    let budget = if budget_tokens == 0 {
        DEFAULT_GLOSSARY_TOKENS
    } else {
        budget_tokens
    };
    let mut terms = HashMap::<String, Accumulator>::new();
    load_entities(conn, space, &mut terms)?;
    apply_memories(conn, space, &mut terms)?;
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
        let mut score = mention_count.max(0) as f64;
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
                score: 1.0,
                source_kind: "memory".to_string(),
                pinned_applied: false,
                space_applied: false,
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

fn pack_prompt(ranked: Vec<Accumulator>, budget: usize) -> DomainGlossary {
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
    }
}

fn uppercase_count(name: &str) -> usize {
    name.chars().filter(|ch| ch.is_uppercase()).count()
}
