import {
  Check,
  Copy,
  Eye,
  History,
  Pencil,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { copyToClipboard, type KoraClient } from "../api/client";
import type {
  InboxItem,
  IngestStatusResponse,
  MemoryBriefing,
  MemoryKind,
  MemoryRecord,
  MemoryRelationItem,
} from "../api/types";
import {
  formatMemoryKind,
  formatMemorySource,
  formatSpaceName,
  friendlyError,
  useI18n,
} from "../i18n";

const KINDS: MemoryKind[] = ["profile", "preference", "principle", "conclusion", "fact"];

interface MemoriesViewProps {
  client: KoraClient;
  space: string | null;
  revision: number;
  focusMemoryId: string | null;
  initialOpenAdd?: boolean;
  onConsumeOpenAdd?: () => void;
  onOpenNote: (id: string) => void;
  onChanged: () => void;
}

export function MemoriesView({
  client,
  space,
  revision,
  focusMemoryId,
  initialOpenAdd,
  onConsumeOpenAdd,
  onOpenNote,
  onChanged,
}: MemoriesViewProps) {
  const { t } = useI18n();
  const [inbox, setInbox] = useState<InboxItem[]>([]);
  const [memories, setMemories] = useState<MemoryRecord[]>([]);
  const [briefing, setBriefing] = useState<MemoryBriefing | null>(null);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [adding, setAdding] = useState(false);
  const [draftText, setDraftText] = useState("");
  const [draftKind, setDraftKind] = useState<MemoryKind>("preference");
  const [draftPinned, setDraftPinned] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [ingestStatus, setIngestStatus] = useState<IngestStatusResponse | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);
  const [copiedOrganize, setCopiedOrganize] = useState(false);
  const [inboxRelations, setInboxRelations] = useState<Record<string, MemoryRelationItem[]>>({});

  useEffect(() => {
    if (initialOpenAdd) {
      setAdding(true);
      onConsumeOpenAdd?.();
    }
  }, [initialOpenAdd, onConsumeOpenAdd]);

  useEffect(() => {
    let cancelled = false;
    const statusPromise =
      typeof client.getIngestStatus === "function"
        ? client.getIngestStatus().catch(() => null)
        : Promise.resolve(null);
    Promise.all([
      client.listInbox(space ?? undefined).catch(() => [] as InboxItem[]),
      client.listMemories({
        space: space ?? undefined,
        includeSuperseded: showHistory,
        limit: 200,
      }),
      client.getBriefing({ budget_tokens: 500, space: space ?? undefined }).catch(() => null),
      statusPromise,
    ])
      .then(([nextInbox, nextMemories, nextBriefing, nextIngest]) => {
        if (cancelled) return;
        setInbox(nextInbox);
        setMemories(nextMemories);
        setBriefing(nextBriefing);
        setIngestStatus(
          nextIngest &&
            typeof nextIngest.total_events === "number" &&
            Array.isArray(nextIngest.sources)
            ? nextIngest
            : null,
        );
        setError(null);
        if (nextInbox.length > 0 && typeof client.listMemoryRelations === "function") {
          void Promise.all(
            nextInbox.slice(0, 12).map(async (item) => {
              const raw = await client
                .listMemoryRelations(item.memory.id)
                .catch(() => [] as MemoryRelationItem[]);
              const rels = Array.isArray(raw)
                ? raw.filter((r): r is MemoryRelationItem => Boolean(r && typeof r.relation === "string"))
                : [];
              return [item.memory.id, rels] as const;
            }),
          ).then((entries) => {
            if (!cancelled) {
              setInboxRelations(Object.fromEntries(entries));
            }
          });
        } else {
          setInboxRelations({});
        }
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(friendlyError(caught, t));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, showHistory, space, t]);

  useEffect(() => {
    if (!focusMemoryId) return;
    document.getElementById(`memory-${focusMemoryId}`)?.scrollIntoView({ block: "center" });
  }, [focusMemoryId, memories]);

  const pinned = memories.filter((memory) => memory.pinned && memory.status === "active");
  const active = memories.filter((memory) => !memory.pinned && memory.status === "active");
  const superseded = memories.filter((memory) => memory.status === "superseded");

  async function copyBriefing() {
    if (!briefing) return;
    try {
      await copyToClipboard(briefing.markdown);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function syncSessions() {
    if (syncing || typeof client.syncLocalIngest !== "function") return;
    setSyncing(true);
    setError(null);
    setSyncNotice(null);
    try {
      const report = await client.syncLocalIngest();
      setSyncNotice(
        report.inserted > 0
          ? t("memories.syncDone", {
              inserted: report.inserted,
              redacted: report.secrets_redacted,
            })
          : t("memories.syncNone"),
      );
      if (typeof client.getIngestStatus === "function") {
        const nextStatus = await client.getIngestStatus().catch(() => null);
        if (nextStatus) setIngestStatus(nextStatus);
      }
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSyncing(false);
    }
  }

  async function copyOrganizePrompt() {
    try {
      await copyToClipboard(t("memories.organizePrompt"));
      setCopiedOrganize(true);
      window.setTimeout(() => setCopiedOrganize(false), 2200);
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function addMemory() {
    const text = draftText.trim();
    if (!text) return;
    try {
      await client.createMemory({
        text,
        kind: draftKind,
        space: space ?? "general",
        source_agent: "human",
        pinned: draftPinned || draftKind === "profile",
      });
      setDraftText("");
      setDraftPinned(false);
      setAdding(false);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  return (
    <div className="h-full overflow-y-auto bg-canvas px-8 py-7">
      <div className="mx-auto flex max-w-[740px] flex-col gap-6">
        <header className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-baseline gap-2.5">
            <h1 className="text-[23px] font-semibold tracking-[-0.03em]">{t("memories.title")}</h1>
            {space && (
              <span className="text-[13px] font-medium text-muted">
                · {formatSpaceName(space, t)}
              </span>
            )}
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              className="btn-quiet"
              onClick={() => setPreviewOpen(true)}
            >
              <Eye size={13.5} strokeWidth={1.65} aria-hidden />
              {t("memories.previewAi")}
            </button>
            <button
              type="button"
              aria-pressed={showHistory}
              className={`btn-quiet ${showHistory ? "border-accent/40 text-accent" : ""}`}
              onClick={() => setShowHistory((open) => !open)}
            >
              <History size={13.5} strokeWidth={1.65} aria-hidden />
              {t("memories.showHistory")}
            </button>
            <button
              type="button"
              className="btn-primary"
              onClick={() => setAdding((open) => !open)}
            >
              <Plus size={14} strokeWidth={2} aria-hidden />
              {t("memories.addMemory")}
            </button>
          </div>
        </header>

        {error && (
          <p role="alert" className="rounded-xl bg-amber/10 px-3.5 py-2.5 text-[13px] text-amber">
            {error}
          </p>
        )}

        {ingestStatus && (
          <section
            data-testid="memory-activity-bar"
            className="flex flex-col gap-2 rounded-2xl border border-line bg-surface/65 px-4 py-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[13px] font-medium text-ink">
                  <ShieldCheck
                    size={14.5}
                    strokeWidth={1.75}
                    className={ingestStatus.gate_active ? "shrink-0 text-emerald" : "shrink-0 text-subtle"}
                    aria-hidden
                  />
                  <span className="truncate tabular-nums">
                    {ingestStatus.total_events > 0
                      ? ingestStatus.pending_dream_events > 0
                        ? t("memories.activitySummary", {
                            total: ingestStatus.total_events,
                            pending: ingestStatus.pending_dream_events,
                          })
                        : t("memories.activityAllOrganized", {
                            total: ingestStatus.total_events,
                          })
                      : t("memories.activityEmpty")}
                  </span>
                </div>
                <p className="mt-0.5 pl-[22px] text-[11.5px] text-subtle">
                  {t("memories.activityPrivacy")}
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  className="btn-quiet h-[28px] px-2.5 text-[12px]"
                  disabled={syncing}
                  onClick={() => void syncSessions()}
                >
                  <RefreshCw
                    size={12.5}
                    strokeWidth={1.7}
                    className={syncing ? "animate-spin" : ""}
                    aria-hidden
                  />
                  {syncing ? t("memories.syncingSessions") : t("memories.syncSessions")}
                </button>
                <button
                  type="button"
                  className="btn-quiet h-[28px] px-2.5 text-[12px]"
                  onClick={() => void copyOrganizePrompt()}
                >
                  {copiedOrganize ? (
                    <Check size={12.5} strokeWidth={2} className="text-emerald" aria-hidden />
                  ) : (
                    <Sparkles size={12.5} strokeWidth={1.7} aria-hidden />
                  )}
                  {copiedOrganize ? t("memories.organizeCopied") : t("memories.askAiOrganize")}
                </button>
              </div>
            </div>
            {syncNotice && (
              <p role="status" className="pl-[22px] text-[12px] text-muted">
                {syncNotice}
              </p>
            )}
          </section>
        )}

        {adding && (
          <form
            className="card flex flex-col gap-3 p-4"
            onSubmit={(event) => {
              event.preventDefault();
              void addMemory();
            }}
          >
            <textarea
              aria-label={t("memories.newMemory")}
              value={draftText}
              autoFocus
              onChange={(event) => setDraftText(event.target.value)}
              placeholder={t("memories.newMemoryPlaceholder")}
              className="field min-h-[78px] resize-y leading-6"
            />
            <div className="flex flex-wrap items-center gap-2.5">
              <select
                aria-label={t("memories.memoryKind")}
                value={draftKind}
                onChange={(event) => setDraftKind(event.target.value as MemoryKind)}
                className="field w-auto min-w-[132px]"
              >
                {KINDS.map((kind) => (
                  <option key={kind} value={kind}>
                    {formatMemoryKind(kind, t)}
                  </option>
                ))}
              </select>
              <label className="inline-flex items-center gap-1.5 text-[12.5px] text-muted">
                <input
                  type="checkbox"
                  checked={draftPinned}
                  onChange={(event) => setDraftPinned(event.target.checked)}
                />
                {t("memories.pinnedLabel")}
              </label>
              <div className="ml-auto flex gap-2">
                <button type="button" className="btn-quiet" onClick={() => setAdding(false)}>
                  {t("common.cancel")}
                </button>
                <button type="submit" className="btn-primary" disabled={!draftText.trim()}>
                  {t("memories.addMemorySubmit")}
                </button>
              </div>
            </div>
          </form>
        )}

        {inbox.length > 0 && (
          <section
            data-testid="pending-review-section"
            className="rounded-2xl border border-accent/20 bg-accent/[0.045] p-4"
          >
            <div className="mb-3 flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Sparkles size={15} strokeWidth={1.7} className="text-accent" aria-hidden />
                <h2 className="text-[14px] font-semibold tracking-[-0.015em]">
                  {t("memories.pendingTitle")}
                </h2>
              </div>
              <span className="pill text-accent">
                {t("memories.pendingCount", { count: inbox.length })}
              </span>
            </div>
            <div className="flex flex-col gap-3">
              {inbox.map((item) => (
                <PendingCard
                  key={item.memory.id}
                  client={client}
                  item={item}
                  relations={inboxRelations[item.memory.id] ?? []}
                  onOpenNote={onOpenNote}
                  onChanged={onChanged}
                  onError={setError}
                />
              ))}
            </div>
          </section>
        )}

        <MemorySection title={t("memories.pinnedSection")} empty={t("memories.pinnedEmpty")}>
          {pinned.map((memory) => (
            <MemoryCard
              key={memory.id}
              client={client}
              memory={memory}
              highlight={memory.id === focusMemoryId}
              onChanged={onChanged}
              onError={setError}
            />
          ))}
        </MemorySection>

        <MemorySection title={t("memories.activeSection")} empty={t("memories.activeEmpty")}>
          {active.map((memory) => (
            <MemoryCard
              key={memory.id}
              client={client}
              memory={memory}
              highlight={memory.id === focusMemoryId}
              onChanged={onChanged}
              onError={setError}
            />
          ))}
        </MemorySection>

        {showHistory && (
          <MemorySection title={t("memories.historySection")} empty={t("memories.historyEmpty")}>
            {superseded.map((memory) => (
              <MemoryCard
                key={memory.id}
                client={client}
                memory={memory}
                highlight={memory.id === focusMemoryId}
                onChanged={onChanged}
                onError={setError}
              />
            ))}
          </MemorySection>
        )}
      </div>

      {previewOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.3)] px-4 backdrop-blur-[6px]"
          onMouseDown={() => setPreviewOpen(false)}
        >
          <div
            role="dialog"
            aria-modal="true"
            aria-label={t("memories.previewAiTitle")}
            className="w-full max-w-[560px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
            onMouseDown={(event) => event.stopPropagation()}
          >
            <div className="flex items-start justify-between gap-3 border-b border-line px-5 py-4">
              <div>
                <h2 className="text-[15.5px] font-semibold tracking-[-0.02em]">
                  {t("memories.previewAiTitle")}
                </h2>
                <p className="mt-0.5 text-[12.5px] text-muted">{t("memories.previewAiHint")}</p>
              </div>
              <button
                type="button"
                aria-label={t("common.close")}
                className="btn-icon"
                onClick={() => setPreviewOpen(false)}
              >
                <X size={15} strokeWidth={1.7} aria-hidden />
              </button>
            </div>
            <div className="max-h-[380px] overflow-y-auto px-5 py-4">
              {briefing?.markdown?.trim() ? (
                <BriefingPreviewList markdown={briefing.markdown} />
              ) : (
                <p className="py-6 text-center text-[13px] text-muted">
                  {t("memories.previewAiEmpty")}
                </p>
              )}
            </div>
            <div className="flex items-center justify-end gap-2 border-t border-line bg-surface px-5 py-3">
              {briefing?.markdown?.trim() && (
                <button type="button" className="btn-quiet" onClick={() => void copyBriefing()}>
                  <Copy size={13} strokeWidth={1.65} aria-hidden />
                  {copied ? t("common.copied") : t("common.copy")}
                </button>
              )}
              <button type="button" className="btn-primary" onClick={() => setPreviewOpen(false)}>
                {t("common.done")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function PendingCard({
  client,
  item,
  relations,
  onOpenNote,
  onChanged,
  onError,
}: {
  client: KoraClient;
  item: InboxItem;
  relations: MemoryRelationItem[];
  onOpenNote: (id: string) => void;
  onChanged: () => void;
  onError: (message: string | null) => void;
}) {
  const { t } = useI18n();
  const [text, setText] = useState(item.memory.text);
  const [pinned, setPinned] = useState(item.memory.pinned);
  const [selectedId, setSelectedId] = useState(item.conflict_candidates[0]?.memory.id ?? "");
  const [pending, setPending] = useState(false);

  useEffect(() => {
    setText(item.memory.text);
    setPinned(item.memory.pinned);
    setSelectedId(item.conflict_candidates[0]?.memory.id ?? "");
  }, [item]);

  async function approve(supersedesId?: string) {
    if (!text.trim() || pending) return;
    setPending(true);
    try {
      await client.approveInbox(item.memory.id, {
        text: text.trim(),
        space: item.memory.space,
        kind: item.memory.kind,
        pinned,
        ...(supersedesId ? { supersedes_id: supersedesId } : {}),
      });
      onError(null);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    } finally {
      setPending(false);
    }
  }

  async function reject() {
    if (pending) return;
    setPending(true);
    try {
      await client.rejectInbox(item.memory.id);
      onError(null);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    } finally {
      setPending(false);
    }
  }

  const sources = item.source_docs && item.source_docs.length > 0
    ? item.source_docs
    : item.memory.source_doc_ids.map((id) => ({ id, title: id, space: item.memory.space }));

  const relationBadges = relations
    .map((rel) => ({
      code: typeof rel?.relation === "string" ? rel.relation.toUpperCase() : "",
      peerText: typeof rel?.peer_text === "string" ? rel.peer_text : undefined,
    }))
    .filter(
      (entry, idx, arr) =>
        ["SUPERSEDE", "CONTRADICT", "COMPLEMENT", "DUPLICATE"].includes(entry.code) &&
        arr.findIndex((other) => other.code === entry.code) === idx,
    );

  return (
    <article className="card p-4">
      <div className="mb-2 flex flex-wrap items-center gap-2 text-[12px] text-muted">
        <span className="font-medium text-ink">{formatMemoryKind(item.memory.kind, t)}</span>
        <span>·</span>
        <span>{formatSpaceName(item.memory.space, t)}</span>
        <span>·</span>
        <span>{formatMemorySource(item.memory.source_agent, t)}</span>
        {relationBadges.length > 0 && (
          <div className="ml-auto flex flex-wrap items-center justify-end gap-1.5">
            {relationBadges.map((rel) => (
              <span
                key={rel.code}
                data-testid={`relation-pill-${rel.code.toLowerCase()}`}
                title={rel.peerText}
                className={`pill whitespace-nowrap text-[11.5px] ${relationBadgeTone(rel.code)}`}
              >
                {t(`memories.relations.${rel.code}`)}
              </span>
            ))}
          </div>
        )}
      </div>

      <textarea
        aria-label={t("memories.newMemory")}
        value={text}
        onChange={(event) => setText(event.target.value)}
        className="field min-h-[70px] resize-y text-[14px] leading-6"
      />

      {sources.length > 0 && (
        <div className="mt-2.5 flex flex-wrap items-center gap-1.5 text-[12px] text-muted">
          <span>{t("memories.pendingSource")}</span>
          {sources.map((src) => (
            <button
              key={src.id}
              type="button"
              className="wikilink"
              onClick={() => onOpenNote(src.id)}
            >
              {src.title}
            </button>
          ))}
        </div>
      )}

      {item.conflict_candidates.length > 0 && (
        <div className="mt-3 rounded-xl border border-line bg-surface p-3">
          <div className="mb-2 text-[12px] font-medium text-muted">
            {t("memories.conflictHeading")}
          </div>
          <div className="flex flex-col gap-2">
            {item.conflict_candidates.map((candidate) => (
              <label
                key={candidate.memory.id}
                className="flex cursor-pointer items-start gap-2.5 rounded-lg p-1.5 text-[13px] hover:bg-card"
              >
                <input
                  type="radio"
                  name={`conflict-${item.memory.id}`}
                  checked={selectedId === candidate.memory.id}
                  onChange={() => setSelectedId(candidate.memory.id)}
                  className="mt-1"
                />
                <span className="min-w-0 flex-1 space-y-1">
                  <span className="block text-muted line-through">
                    {candidate.memory.text}
                  </span>
                </span>
              </label>
            ))}
          </div>
        </div>
      )}

      <div className="mt-3.5 flex flex-wrap items-center gap-2">
        <label className="mr-auto inline-flex items-center gap-1.5 text-[12.5px] text-muted">
          <input
            type="checkbox"
            checked={pinned}
            onChange={(event) => setPinned(event.target.checked)}
          />
          {t("memories.pinnedLabel")}
        </label>
        <button type="button" className="btn-quiet" disabled={pending} onClick={() => void reject()}>
          {t("memories.reject")}
        </button>
        {item.conflict_candidates.length > 0 ? (
          <>
            <button
              type="button"
              className="btn-quiet"
              disabled={pending}
              onClick={() => void approve()}
            >
              {t("memories.approveNew")}
            </button>
            <button
              type="button"
              className="btn-primary"
              disabled={pending || !selectedId}
              onClick={() => void approve(selectedId)}
            >
              <Check size={13.5} strokeWidth={2} aria-hidden />
              {t("memories.approveSupersede")}
            </button>
          </>
        ) : (
          <button
            type="button"
            className="btn-primary"
            disabled={pending || !text.trim()}
            onClick={() => void approve()}
          >
            <Check size={13.5} strokeWidth={2} aria-hidden />
            {t("memories.approveNew")}
          </button>
        )}
      </div>
    </article>
  );
}

function relationBadgeTone(relation: string): string {
  if (relation === "CONTRADICT") return "text-amber";
  if (relation === "SUPERSEDE") return "text-accent";
  if (relation === "COMPLEMENT") return "text-emerald";
  return "text-muted";
}

function BriefingPreviewList({ markdown }: { markdown: string }) {
  const { t } = useI18n();
  const sections = parseBriefingSections(markdown, t);
  if (sections.length === 0) {
    return (
      <p className="py-6 text-center text-[13px] text-muted">{t("memories.previewAiEmpty")}</p>
    );
  }
  return (
    <div data-testid="briefing-preview-list" className="flex flex-col gap-4">
      {sections.map((section, sectionIdx) => (
        <div key={`${section.heading}-${sectionIdx}`} className="flex flex-col gap-2">
          <h3 className="text-[12px] font-semibold tracking-[0.02em] text-subtle">
            {section.heading}
          </h3>
          <ul className="flex flex-col gap-2">
            {section.items.map((item, itemIdx) => (
              <li
                key={itemIdx}
                className="flex items-start gap-2.5 rounded-xl bg-surface/80 px-3.5 py-2.5 text-[13.5px] leading-6 text-ink"
              >
                <span
                  className="mt-[9px] h-1.5 w-1.5 shrink-0 rounded-full bg-accent/75"
                  aria-hidden
                />
                <span>{item}</span>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

function parseBriefingSections(
  markdown: string,
  t: (key: string) => string,
): Array<{ heading: string; items: string[] }> {
  const sections: Array<{ heading: string; items: string[] }> = [];
  let current: { heading: string; items: string[] } | null = null;

  const mapHeading = (raw: string): string => {
    const clean = raw.replace(/^#+\s*/, "").trim();
    const lower = clean.toLowerCase();
    if (lower.includes("core profile") || lower.includes("preference")) {
      return t("memories.previewSections.core");
    }
    if (lower.includes("relevant") || lower.includes("active")) {
      return t("memories.previewSections.relevant");
    }
    return clean || t("memories.previewSections.general");
  };

  for (const rawLine of markdown.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("<!--")) continue;
    if (/^#{1,6}\s+/.test(line)) {
      current = { heading: mapHeading(line), items: [] };
      sections.push(current);
      continue;
    }
    const cleanItem = line.replace(/^[-*•]\s+/, "").trim();
    if (!cleanItem) continue;
    if (!current) {
      current = { heading: t("memories.previewSections.general"), items: [] };
      sections.push(current);
    }
    current.items.push(cleanItem);
  }
  return sections.filter((section) => section.items.length > 0);
}

function MemorySection({
  title,
  empty,
  children,
}: {
  title: string;
  empty: string;
  children: ReactNode;
}) {
  const list = Array.isArray(children) ? children : [children];
  const present = list.some(Boolean);
  return (
    <section>
      <h2 className="mb-2.5 text-[12px] font-semibold tracking-[0.02em] text-subtle">{title}</h2>
      <div className="flex flex-col gap-2.5">
        {present ? (
          children
        ) : (
          <p className="rounded-xl border border-dashed border-line px-4 py-5 text-[13px] text-muted">
            {empty}
          </p>
        )}
      </div>
    </section>
  );
}

function MemoryCard({
  client,
  memory,
  highlight,
  onChanged,
  onError,
}: {
  client: KoraClient;
  memory: MemoryRecord;
  highlight: boolean;
  onChanged: () => void;
  onError: (message: string | null) => void;
}) {
  const { t } = useI18n();
  const [editing, setEditing] = useState(false);
  const [editText, setEditText] = useState(memory.text);
  const [editKind, setEditKind] = useState<MemoryKind>(memory.kind);
  const [openSupersede, setOpenSupersede] = useState(false);
  const [supersedeText, setSupersedeText] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const superseded = memory.status === "superseded";

  useEffect(() => {
    setEditText(memory.text);
    setEditKind(memory.kind);
  }, [memory.kind, memory.text]);

  async function togglePin() {
    try {
      await client.setPin(memory.id, !memory.pinned);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    }
  }

  async function saveEdit() {
    const next = editText.trim();
    if (!next) return;
    try {
      await client.updateMemory(memory.id, { text: next, kind: editKind });
      setEditing(false);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    }
  }

  async function supersede() {
    const text = supersedeText.trim();
    if (!text) return;
    try {
      await client.supersedeMemory(memory.id, {
        text,
        kind: memory.kind,
        space: memory.space,
        source_agent: "human",
        source_doc_ids: memory.source_doc_ids,
      });
      setSupersedeText("");
      setOpenSupersede(false);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    }
  }

  async function remove() {
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    try {
      await client.deleteMemory(memory.id);
      onChanged();
    } catch (caught) {
      onError(friendlyError(caught, t));
    }
  }

  const usageLabel = memory.pinned
    ? t("memories.pinnedLabel")
    : memory.access_count > 0
      ? t("memories.usedCount", { count: memory.access_count })
      : t("memories.neverUsed");

  return (
    <article
      id={`memory-${memory.id}`}
      className={`group card px-4 py-3.5 transition-colors hover:border-ink/15 ${
        highlight ? "ring-2 ring-accent/40" : ""
      }`}
    >
      {editing ? (
        <form
          className="flex flex-col gap-2.5"
          onSubmit={(event) => {
            event.preventDefault();
            void saveEdit();
          }}
        >
          <textarea
            aria-label={t("memories.newMemory")}
            value={editText}
            autoFocus
            onChange={(event) => setEditText(event.target.value)}
            className="field min-h-[72px] resize-y text-[14px] leading-6"
          />
          <div className="flex items-center gap-2">
            <select
              aria-label={t("memories.memoryKind")}
              value={editKind}
              onChange={(event) => setEditKind(event.target.value as MemoryKind)}
              className="field w-auto min-w-[128px]"
            >
              {KINDS.map((kind) => (
                <option key={kind} value={kind}>
                  {formatMemoryKind(kind, t)}
                </option>
              ))}
            </select>
            <div className="ml-auto flex gap-2">
              <button type="button" className="btn-quiet" onClick={() => setEditing(false)}>
                {t("common.cancel")}
              </button>
              <button type="submit" className="btn-primary" disabled={!editText.trim()}>
                {t("common.save")}
              </button>
            </div>
          </div>
        </form>
      ) : (
        <>
          <p
            className={`text-[14.5px] leading-[1.65] ${
              superseded ? "text-muted line-through" : "text-ink"
            }`}
          >
            {memory.text}
          </p>

          <div className="mt-2.5 flex min-h-[28px] flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5 text-[12px] text-subtle">
              <span>{formatMemoryKind(memory.kind, t)}</span>
              <span>·</span>
              <span>{formatSpaceName(memory.space, t)}</span>
              <span>·</span>
              <span className={memory.pinned ? "text-accent" : ""}>{usageLabel}</span>
              {superseded && (
                <>
                  <span>·</span>
                  <span>{t("memories.superseded")}</span>
                </>
              )}
              {memory.superseded_by && (
                <button
                  type="button"
                  className="ml-1 text-accent hover:underline"
                  onClick={() =>
                    document
                      .getElementById(`memory-${memory.superseded_by}`)
                      ?.scrollIntoView({ block: "center" })
                  }
                >
                  {t("memories.supersededBy")}
                </button>
              )}
            </div>

            {!superseded && (
              <div
                className={`flex shrink-0 items-center gap-0.5 transition-opacity focus-within:opacity-100 group-hover:opacity-100 ${
                  confirmDelete ? "opacity-100" : "opacity-0"
                }`}
              >
                <button
                  type="button"
                  className="btn-icon"
                  aria-label={memory.pinned ? t("common.unpin") : t("common.pin")}
                  title={memory.pinned ? t("common.unpin") : t("common.pin")}
                  onClick={() => void togglePin()}
                >
                  {memory.pinned ? (
                    <PinOff size={13.5} strokeWidth={1.65} aria-hidden />
                  ) : (
                    <Pin size={13.5} strokeWidth={1.65} aria-hidden />
                  )}
                </button>
                <button
                  type="button"
                  className="btn-icon"
                  aria-label={t("common.edit")}
                  title={t("common.edit")}
                  onClick={() => {
                    setOpenSupersede(false);
                    setEditing(true);
                  }}
                >
                  <Pencil size={13.5} strokeWidth={1.65} aria-hidden />
                </button>
                <button
                  type="button"
                  className="btn-icon"
                  aria-label={t("memories.supersede")}
                  title={t("memories.supersede")}
                  onClick={() => setOpenSupersede((open) => !open)}
                >
                  <RefreshCw size={13.5} strokeWidth={1.65} aria-hidden />
                </button>
                {confirmDelete ? (
                  <span className="ml-1 inline-flex items-center gap-1">
                    <button
                      type="button"
                      data-testid="confirm-delete-pill"
                      className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded-lg border border-amber/35 bg-amber/12 px-2.5 text-[12px] font-medium text-amber transition-colors hover:bg-amber/20"
                      aria-label={t("common.confirmDelete")}
                      onClick={() => void remove()}
                    >
                      <Trash2 size={12.5} strokeWidth={1.7} aria-hidden />
                      <span>{t("common.confirmDelete")}</span>
                    </button>
                    <button
                      type="button"
                      className="btn-icon"
                      aria-label={t("common.cancel")}
                      title={t("common.cancel")}
                      onClick={() => setConfirmDelete(false)}
                    >
                      <X size={13} strokeWidth={1.7} aria-hidden />
                    </button>
                  </span>
                ) : (
                  <button
                    type="button"
                    className="btn-icon"
                    aria-label={t("common.delete")}
                    title={t("common.delete")}
                    onClick={() => void remove()}
                  >
                    <Trash2 size={13.5} strokeWidth={1.65} aria-hidden />
                  </button>
                )}
              </div>
            )}
          </div>
        </>
      )}

      {openSupersede && !editing && (
        <form
          className="mt-3 flex flex-col gap-2 border-t border-line pt-3"
          onSubmit={(event) => {
            event.preventDefault();
            void supersede();
          }}
        >
          <textarea
            aria-label={t("memories.supersedeAria")}
            value={supersedeText}
            autoFocus
            onChange={(event) => setSupersedeText(event.target.value)}
            placeholder={t("memories.replacement")}
            className="field min-h-[64px]"
          />
          <div className="flex justify-end gap-2">
            <button
              type="button"
              className="btn-quiet"
              onClick={() => setOpenSupersede(false)}
            >
              {t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={!supersedeText.trim()}>
              {t("memories.supersede")}
            </button>
          </div>
        </form>
      )}
    </article>
  );
}
