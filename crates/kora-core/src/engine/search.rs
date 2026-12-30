use crate::gate::{GateDecision, GateLabel};
use crate::graph::{graph_neighbors, GraphNeighborhood, GraphNode};
use crate::memory::{list_memories, recall_memories_from_vector, MemoryHit};
use crate::search::{
    hybrid_search_with_vector, FindScope, SearchHit, SearchMode, SearchQuery, UnifiedFindQuery,
    UnifiedFindResult,
};
use crate::vault::list_notes;
use crate::{KoraError, KoraResult};

use super::KoraEngine;

impl KoraEngine {
    pub fn search(&self, query: &SearchQuery) -> KoraResult<Vec<SearchHit>> {
        let query_vector = if query.limit == 0
            || query.query.trim().is_empty()
            || matches!(query.mode, SearchMode::Bm25)
        {
            Vec::new()
        } else {
            self.embedder.embed(&query.query)
        };
        let model = self.embedder.model_name().to_string();
        let conn = self.lock()?;
        hybrid_search_with_vector(&conn, query, &query_vector, &model)
    }

    pub fn unified_find(&self, query: &UnifiedFindQuery) -> KoraResult<UnifiedFindResult> {
        let limit = if query.limit == 0 { 8 } else { query.limit };
        let raw_query = query
            .query
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let related_to = query
            .related_to
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let mut gate_decision: Option<GateDecision> = None;
        if self.gate.is_active() && raw_query.is_some() && related_to.is_none() {
            let text = raw_query.unwrap_or("");
            let space_str = query.space.as_deref().unwrap_or("general");
            let decision = self.gate.decide_gate(text, space_str, "")?;
            if is_conversational_query(text)
                && decision.label == GateLabel::Abstain
                && decision.p_abstain >= 0.70
            {
                return Ok(UnifiedFindResult {
                    notes: Vec::new(),
                    recent_notes: Vec::new(),
                    memories: Vec::new(),
                    related_entities: Vec::new(),
                    gate_decision: Some(decision),
                    gate_abstained: true,
                });
            }
            gate_decision = Some(decision);
        }
        let query_vector = match raw_query {
            Some(value) => self.embedder.embed(value),
            None => Vec::new(),
        };
        let model = self.embedder.model_name().to_string();
        let mut result = {
            let conn = self.lock()?;
            let mut result = UnifiedFindResult {
                notes: Vec::new(),
                recent_notes: Vec::new(),
                memories: Vec::new(),
                related_entities: Vec::new(),
                gate_decision: None,
                gate_abstained: false,
            };
            match raw_query {
                None => {
                    if matches!(query.scope, FindScope::All | FindScope::Notes) {
                        result.recent_notes = list_notes(
                            &conn,
                            query.space.as_deref(),
                            i64::try_from(limit).unwrap_or(i64::MAX),
                            0,
                        )?;
                    }
                    if matches!(query.scope, FindScope::All | FindScope::Memories) {
                        result.memories = list_memories(
                            &conn,
                            Some("active"),
                            query.space.as_deref(),
                            false,
                            limit,
                        )?
                        .into_iter()
                        .map(|memory| MemoryHit {
                            score: memory.effective_strength,
                            memory,
                        })
                        .collect();
                    }
                }
                Some(text) => {
                    if matches!(query.scope, FindScope::All | FindScope::Notes) {
                        let mut search = SearchQuery::new(text);
                        search.space = query.space.clone();
                        search.limit = limit;
                        search.dedup_by_doc = true;
                        result.notes =
                            hybrid_search_with_vector(&conn, &search, &query_vector, &model)?;
                    }
                    if matches!(query.scope, FindScope::All | FindScope::Memories) {
                        result.memories = recall_memories_from_vector(
                            &conn,
                            text,
                            &query_vector,
                            query.space.as_deref(),
                            false,
                            limit,
                        )?;
                    }
                }
            }
            if let Some(related) = related_to {
                match graph_neighbors(&conn, related, 1, limit) {
                    Ok(neighborhood) => {
                        result.related_entities = neighborhood_nodes(neighborhood);
                    }
                    Err(KoraError::NotFound { .. } | KoraError::Invalid { .. }) => {}
                    Err(err) => return Err(err),
                }
            }
            result
        };
        if let (Some(decision), Some(text)) = (gate_decision, raw_query) {
            self.rerank_unified_find_with_gate(&mut result, text)?;
            result.gate_decision = Some(decision);
        }
        Ok(result)
    }

    fn rerank_unified_find_with_gate(
        &self,
        result: &mut UnifiedFindResult,
        query: &str,
    ) -> KoraResult<()> {
        let note_n = result.notes.len().min(6);
        for hit in result.notes.iter_mut().take(note_n) {
            let candidate = if hit.snippet.trim().is_empty() {
                hit.title.as_str()
            } else {
                hit.snippet.as_str()
            };
            let scored = self
                .gate
                .score_candidate(query, candidate, "", "", "note")?;
            hit.score = f64::from(scored.p_relevant);
        }
        result.notes[..note_n].sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let memory_n = result.memories.len().min(6);
        for hit in result.memories.iter_mut().take(memory_n) {
            let scored = self.gate.score_candidate(
                query,
                &hit.memory.text,
                "",
                &hit.memory.updated_at,
                "memory",
            )?;
            hit.score = f64::from(scored.p_relevant);
        }
        result.memories[..memory_n].sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(())
    }
}

fn is_conversational_query(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.contains('?') || trimmed.contains('？') {
        return true;
    }
    if trimmed.split_whitespace().count() >= 5 {
        return true;
    }
    trimmed
        .chars()
        .filter(|ch| crate::tokenizer::is_cjk_han(*ch))
        .count()
        >= 12
}

fn neighborhood_nodes(neighborhood: GraphNeighborhood) -> Vec<GraphNode> {
    let mut nodes = Vec::with_capacity(neighborhood.nodes.len() + 1);
    nodes.push(neighborhood.matched);
    nodes.extend(neighborhood.nodes);
    nodes
}
