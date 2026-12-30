use crate::dream::{
    blocked_text_preview, dream_pull as pull_dream_batch,
    export_whisper_correction_pairs as export_whisper_pairs, mark_events_processed,
    reject_low_quality_proposal, relation_label_name, DreamBlockedProposal, DreamCommitInput,
    DreamCommitReport, DreamPullBatch, DreamPullOptions, WhisperCorrectionPair,
};
use crate::gate::{RelationLabel, SafetyLabel};
use crate::ingest::{
    collect_l0_events, commit_raw_events, count_raw_events, ingest_status,
    list_unconsolidated_events, mark_events_consolidated, redact_secrets, IngestReport,
    L0IngestConfig, L0IngestStatus, RawEvent,
};
use crate::memory::{
    add_memory_relation, commit_draft, prepare_proposal, MemoryView, ProposeMemoryInput,
};
use crate::KoraResult;

use super::KoraEngine;

impl KoraEngine {
    /// Parse configured L0 sources outside the SQLite mutex, then commit in one short lock.
    pub fn ingest_l0(&self, config: &L0IngestConfig) -> KoraResult<IngestReport> {
        let events = collect_l0_events(config)?;
        let conn = self.lock()?;
        commit_raw_events(&conn, &events)
    }

    /// Discover default L0 sources, then read aggregate ingest counters.
    pub fn l0_ingest_status(&self) -> KoraResult<L0IngestStatus> {
        let discovered = L0IngestConfig::discover_default();
        let conn = self.lock()?;
        ingest_status(&conn, &discovered)
    }

    /// Ingest the default on-disk L0 sources discovered on this machine.
    pub fn sync_local_l0(&self) -> KoraResult<IngestReport> {
        self.ingest_l0(&L0IngestConfig::discover_default())
    }

    pub fn list_unconsolidated_events(&self, limit: usize) -> KoraResult<Vec<RawEvent>> {
        let conn = self.lock()?;
        list_unconsolidated_events(&conn, limit)
    }

    pub fn mark_events_consolidated(&self, ids: &[String]) -> KoraResult<usize> {
        let conn = self.lock()?;
        mark_events_consolidated(&conn, ids)
    }

    pub fn count_raw_events(&self) -> KoraResult<(usize, usize)> {
        let conn = self.lock()?;
        count_raw_events(&conn)
    }

    /// Pull unconsolidated L0 events for a System-2 dreaming pass.
    pub fn dream_pull(&self, opts: &DreamPullOptions) -> KoraResult<DreamPullBatch> {
        let conn = self.lock()?;
        pull_dream_batch(&conn, opts)
    }

    /// Commit dreaming proposals into the Inbox and mark pulled events processed.
    ///
    /// Safety and relation inference run outside the SQLite mutex. Proposals
    /// always land as `inbox` and never become `active` here.
    pub fn dream_commit(&self, input: &DreamCommitInput) -> KoraResult<DreamCommitReport> {
        let agent = {
            let trimmed = input.agent.trim();
            if trimmed.is_empty() {
                "kora-dream"
            } else {
                trimmed
            }
        };
        let mut blocked_unsafe = Vec::new();
        let mut rejected_low_quality = Vec::new();
        let mut proposals_created = Vec::new();
        let mut relations_recorded = 0usize;

        for proposal in &input.proposals {
            let (clean_text, _) = redact_secrets(&proposal.text);
            let clean_text = clean_text.trim().to_string();
            if clean_text.is_empty() {
                continue;
            }
            if let Some(reason) = reject_low_quality_proposal(&clean_text) {
                rejected_low_quality.push(DreamBlockedProposal {
                    text_preview: blocked_text_preview(&clean_text),
                    reason: reason.to_string(),
                    p_unsafe: 0.0,
                });
                continue;
            }

            let mut gated_relations = Vec::new();
            if self.gate.is_active() {
                let safety = self.gate.check_safety(&clean_text, "verified_transcript")?;
                if safety.label == SafetyLabel::Unsafe && safety.p_unsafe >= 0.75 {
                    blocked_unsafe.push(DreamBlockedProposal {
                        text_preview: blocked_text_preview(&clean_text),
                        reason: "unsafe".to_string(),
                        p_unsafe: safety.p_unsafe,
                    });
                    continue;
                }
                if let Some(analysis) = self.analyze_memory_proposal(
                    &clean_text,
                    Some(proposal.space.as_str()).filter(|value| !value.trim().is_empty()),
                    "verified_transcript",
                )? {
                    gated_relations = analysis.relations;
                }
            }

            let kind = proposal.kind.trim();
            let space = proposal.space.trim();
            let draft_input = ProposeMemoryInput {
                text: clean_text,
                kind: (!kind.is_empty()).then(|| kind.to_string()),
                space: (!space.is_empty()).then(|| space.to_string()),
                importance: None,
                source_agent: Some(agent.to_string()),
                source_doc_ids: Vec::new(),
                supersedes_hint: proposal
                    .replaces_hint
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string),
            };
            let draft = prepare_proposal(self.embedder.as_ref(), &draft_input)?;
            let record = {
                let conn = self.lock()?;
                commit_draft(&conn, &draft)?
            };
            proposals_created.push(record.id.clone());

            for relation in gated_relations {
                if relation.decision.label == RelationLabel::Unrelated {
                    continue;
                }
                if relation.decision.confidence < 0.65 {
                    continue;
                }
                let conn = self.lock()?;
                add_memory_relation(
                    &conn,
                    &record.id,
                    &relation.existing_id,
                    MemoryView::Semantic,
                    relation_label_name(relation.decision.label),
                    f64::from(relation.decision.confidence),
                )?;
                relations_recorded += 1;
            }
        }

        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let events_marked_processed = {
            let conn = self.lock()?;
            mark_events_processed(&conn, &input.event_ids, &now)?
        };

        Ok(DreamCommitReport {
            events_marked_processed,
            proposals_created,
            relations_recorded,
            blocked_unsafe,
            rejected_low_quality,
        })
    }

    /// Export WhisperFlow human-correction pairs for the ASR flywheel.
    pub fn export_whisper_correction_pairs(
        &self,
        limit: usize,
    ) -> KoraResult<Vec<WhisperCorrectionPair>> {
        let conn = self.lock()?;
        export_whisper_pairs(&conn, limit)
    }
}
