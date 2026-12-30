use crate::gate::{RelationDecision, SafetyDecision};
use crate::graph::{sync_memory_graph, unlink_target};
use crate::memory::{
    add_memory_relation, apply_memory_update, approve_prepared, commit_draft, compile_briefing,
    compile_context_from_vector, delete_memory, find_conflict_candidates_from_vector, list_inbox,
    list_memories, list_memory_relations, prepare_creation, prepare_memory_update,
    prepare_proposal, prepare_revision, recall_memories_from_vector, reject_inbox_item, set_pin,
    supersede_with_draft, AgentContext, ConflictCandidate, CreateMemoryInput, InboxItem,
    MemoryBriefing, MemoryHit, MemoryRecord, MemoryRelationEdge, MemoryView, ProposeMemoryInput,
    UpdateMemoryInput,
};
use crate::KoraResult;

use super::KoraEngine;

/// One existing memory scored against a proposal by Kora-Gate.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryProposalRelation {
    pub existing_id: String,
    pub existing_text: String,
    pub decision: RelationDecision,
}

/// Safety + relation analysis for an inbox proposal when Kora-Gate is active.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryProposalAnalysis {
    pub safety: SafetyDecision,
    pub relations: Vec<MemoryProposalRelation>,
}

impl KoraEngine {
    pub fn add_memory_relation(
        &self,
        src_id: &str,
        dst_id: &str,
        view: MemoryView,
        relation: &str,
        confidence: f64,
    ) -> KoraResult<MemoryRelationEdge> {
        let conn = self.lock()?;
        add_memory_relation(&conn, src_id, dst_id, view, relation, confidence)
    }

    pub fn list_memory_relations(
        &self,
        memory_id: &str,
        view_filter: Option<MemoryView>,
    ) -> KoraResult<Vec<MemoryRelationEdge>> {
        let conn = self.lock()?;
        list_memory_relations(&conn, memory_id, view_filter)
    }

    pub fn propose_memory(&self, input: &ProposeMemoryInput) -> KoraResult<MemoryRecord> {
        let draft = prepare_proposal(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        commit_draft(&conn, &draft)
    }

    pub fn create_memory(&self, input: &CreateMemoryInput) -> KoraResult<MemoryRecord> {
        let draft = prepare_creation(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        let record = commit_draft(&conn, &draft)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn list_memories(
        &self,
        status_filter: Option<&str>,
        space_filter: Option<&str>,
        include_superseded: bool,
        limit: usize,
    ) -> KoraResult<Vec<MemoryRecord>> {
        let conn = self.lock()?;
        list_memories(
            &conn,
            status_filter,
            space_filter,
            include_superseded,
            limit,
        )
    }

    pub fn list_inbox(&self, space_filter: Option<&str>) -> KoraResult<Vec<InboxItem>> {
        let conn = self.lock()?;
        list_inbox(&conn, self.embedder.as_ref(), space_filter)
    }

    pub fn find_conflict_candidates(
        &self,
        text: &str,
        space: Option<&str>,
        threshold: f32,
        limit: usize,
    ) -> KoraResult<Vec<ConflictCandidate>> {
        if limit == 0 || text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let vector = self.embedder.embed(text);
        let conn = self.lock()?;
        find_conflict_candidates_from_vector(&conn, &vector, space, threshold, limit)
    }

    /// Run Kora-Gate safety + relation analysis for a proposed memory.
    ///
    /// Returns `Ok(None)` when the gate is inactive so v3 inbox behavior stays
    /// unchanged. Safety, candidate lookup, and relation classification never
    /// hold the SQLite mutex across ONNX inference.
    pub fn analyze_memory_proposal(
        &self,
        text: &str,
        space: Option<&str>,
        provenance: &str,
    ) -> KoraResult<Option<MemoryProposalAnalysis>> {
        if !self.gate.is_active() {
            return Ok(None);
        }
        let safety = self.gate.check_safety(text, provenance)?;
        let threshold = if self.embedder.is_neural() {
            0.25
        } else {
            0.05
        };
        let candidates = self.find_conflict_candidates(text, space, threshold, 3)?;
        let mut relations = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            let decision = self.gate.classify_relation(
                &candidate.memory.text,
                text,
                &candidate.memory.created_at,
                "",
            )?;
            relations.push(MemoryProposalRelation {
                existing_id: candidate.memory.id,
                existing_text: candidate.memory.text,
                decision,
            });
        }
        Ok(Some(MemoryProposalAnalysis { safety, relations }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn approve_inbox_item(
        &self,
        id: &str,
        edited_text: Option<&str>,
        space: Option<&str>,
        kind: Option<&str>,
        pinned: Option<bool>,
        supersedes_id: Option<&str>,
    ) -> KoraResult<MemoryRecord> {
        let revision = prepare_revision(self.embedder.as_ref(), edited_text, space, kind)?;
        let conn = self.lock()?;
        let record = approve_prepared(&conn, id, pinned, supersedes_id, &revision)?;
        if let Some(old_id) = supersedes_id {
            unlink_target(&conn, "memory", old_id)?;
        }
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn reject_inbox_item(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        reject_inbox_item(&conn, id)
    }

    pub fn supersede_memory(
        &self,
        old_id: &str,
        new_input: &CreateMemoryInput,
    ) -> KoraResult<MemoryRecord> {
        let draft = prepare_creation(self.embedder.as_ref(), new_input)?;
        let conn = self.lock()?;
        let record = supersede_with_draft(&conn, old_id, &draft)?;
        unlink_target(&conn, "memory", old_id)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn set_pin(&self, id: &str, pinned: bool) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        set_pin(&conn, id, pinned)
    }

    pub fn delete_memory(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        delete_memory(&conn, id)
    }

    pub fn update_memory(&self, id: &str, input: &UpdateMemoryInput) -> KoraResult<MemoryRecord> {
        let prepared = prepare_memory_update(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        let record = apply_memory_update(&conn, id, &prepared)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn recall_memories(
        &self,
        query: &str,
        space: Option<&str>,
        include_superseded: bool,
        limit: usize,
    ) -> KoraResult<Vec<MemoryHit>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let query_vector = self.embedder.embed(query);
        let conn = self.lock()?;
        recall_memories_from_vector(
            &conn,
            query,
            &query_vector,
            space,
            include_superseded,
            limit,
        )
    }

    pub fn compile_briefing(
        &self,
        budget_tokens: usize,
        space: Option<&str>,
    ) -> KoraResult<MemoryBriefing> {
        let conn = self.lock()?;
        compile_briefing(&conn, budget_tokens, space)
    }

    pub fn compile_context(
        &self,
        space: Option<&str>,
        topic: Option<&str>,
        budget_tokens: usize,
    ) -> KoraResult<AgentContext> {
        let topic = topic.map(str::trim).filter(|value| !value.is_empty());
        let topic_vector = match topic {
            Some(value) => self.embedder.embed(value),
            None => Vec::new(),
        };
        let conn = self.lock()?;
        compile_context_from_vector(&conn, space, topic, &topic_vector, budget_tokens)
    }
}
