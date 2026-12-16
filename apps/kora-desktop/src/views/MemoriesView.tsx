import { ChevronDown, Copy, Pin, PinOff, RefreshCw, Trash2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { copyToClipboard, errorMessage, type KoraClient } from "../api/client";
import type { MemoryBriefing, MemoryKind, MemoryRecord, SpaceSummary } from "../api/types";
import { SpaceFilterBar } from "../components/Sidebar";
import { useI18n } from "../i18n";

const KINDS: MemoryKind[] = ["profile", "preference", "principle", "conclusion", "fact"];

interface MemoriesViewProps {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  revision: number;
  focusMemoryId: string | null;
  onSpaceChange: (space: string | null) => void;
  onChanged: () => void;
}

export function MemoriesView({
  client,
  space,
  spaces,
  revision,
  focusMemoryId,
  onSpaceChange,
  onChanged,
}: MemoriesViewProps) {
  const { t } = useI18n();
  const [briefing, setBriefing] = useState<MemoryBriefing | null>(null);
  const [briefingOpen, setBriefingOpen] = useState(true);
  const [memories, setMemories] = useState<MemoryRecord[]>([]);
  const [showHistory, setShowHistory] = useState(false);
  const [adding, setAdding] = useState(false);
  const [draftText, setDraftText] = useState("");
  const [draftKind, setDraftKind] = useState<MemoryKind>("principle");
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      client.getBriefing({ budget_tokens: 500, space: space ?? undefined }),
      client.listMemories({
        space: space ?? undefined,
        includeSuperseded: showHistory,
        limit: 200,
      }),
    ])
      .then(([nextBriefing, nextMemories]) => {
        if (cancelled) return;
        setBriefing(nextBriefing);
        setMemories(nextMemories);
        setError(null);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(errorMessage(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, showHistory, space]);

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
      setError(errorMessage(caught));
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
        pinned: draftKind === "profile" || draftKind === "preference",
      });
      setDraftText("");
      setAdding(false);
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    }
  }

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto flex max-w-3xl flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-[26px] font-semibold tracking-[-0.03em]">{t("memories.title")}</h1>
            <p className="mt-1 text-[13px] text-muted">{t("memories.subtitle")}</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button type="button" className="btn-quiet" onClick={onChanged}>
              <RefreshCw size={13} strokeWidth={1.5} aria-hidden />
              {t("common.refresh")}
            </button>
            <button type="button" className="btn-primary" onClick={() => setAdding((open) => !open)}>
              {t("memories.addMemory")}
            </button>
          </div>
        </header>
        <SpaceFilterBar spaces={spaces} space={space} onSpaceChange={onSpaceChange} />
        <label className="inline-flex items-center gap-2 text-[13px] text-muted">
          <input type="checkbox" checked={showHistory} onChange={(event) => setShowHistory(event.target.checked)} />
          {t("memories.showHistory")}
        </label>
        {error && (
          <p role="alert" className="text-[13px] text-amber">
            {error}
          </p>
        )}
        <section className="card overflow-hidden">
          <button
            type="button"
            className="flex w-full items-center gap-2 px-4 py-3 text-left"
            aria-expanded={briefingOpen}
            onClick={() => setBriefingOpen((open) => !open)}
          >
            <ChevronDown size={15} strokeWidth={1.5} className={briefingOpen ? "" : "-rotate-90"} aria-hidden />
            <span className="font-medium">{t("memories.briefing")}</span>
            <span className="text-[12px] text-muted">{t("memories.under500")}</span>
            {briefing && <span className="pill ml-auto">{t("memories.tokens", { count: briefing.token_estimate })}</span>}
          </button>
          {briefingOpen && briefing && (
            <div className="border-t border-line px-4 py-3">
              <div className="mb-2 flex justify-end">
                <button type="button" className="btn-quiet" onClick={() => void copyBriefing()}>
                  <Copy size={13} strokeWidth={1.5} aria-hidden />
                  {copied ? t("common.copied") : t("common.copy")}
                </button>
              </div>
              <pre className="whitespace-pre-wrap font-sans text-[13px] leading-6 text-ink">{briefing.markdown}</pre>
            </div>
          )}
        </section>
        {adding && (
          <form
            className="card flex flex-col gap-2 p-4"
            onSubmit={(event) => {
              event.preventDefault();
              void addMemory();
            }}
          >
            <textarea
              aria-label={t("memories.newMemory")}
              value={draftText}
              onChange={(event) => setDraftText(event.target.value)}
              placeholder={t("memories.newMemoryPlaceholder")}
              className="field min-h-[72px]"
            />
            <div className="flex gap-2">
              <select
                aria-label={t("memories.memoryKind")}
                value={draftKind}
                onChange={(event) => setDraftKind(event.target.value as MemoryKind)}
                className="field max-w-[180px]"
              >
                {KINDS.map((kind) => (
                  <option key={kind} value={kind}>
                    {kind}
                  </option>
                ))}
              </select>
              <button type="submit" className="btn-primary">
                {t("memories.addMemorySubmit")}
              </button>
            </div>
          </form>
        )}
        <MemorySection title={t("memories.pinnedSection")} empty={t("memories.pinnedEmpty")}>
          {pinned.map((memory) => (
            <MemoryCard key={memory.id} client={client} memory={memory} highlight={memory.id === focusMemoryId} onChanged={onChanged} onError={setError} />
          ))}
        </MemorySection>
        <MemorySection title={t("memories.activeSection")} empty={t("memories.activeEmpty")}>
          {active.map((memory) => (
            <MemoryCard key={memory.id} client={client} memory={memory} highlight={memory.id === focusMemoryId} onChanged={onChanged} onError={setError} />
          ))}
        </MemorySection>
        {showHistory && (
          <MemorySection title={t("memories.historySection")} empty={t("memories.historyEmpty")}>
            {superseded.map((memory) => (
              <MemoryCard key={memory.id} client={client} memory={memory} highlight={memory.id === focusMemoryId} onChanged={onChanged} onError={setError} />
            ))}
          </MemorySection>
        )}
      </div>
    </div>
  );
}

function MemorySection({ title, empty, children }: { title: string; empty: string; children: ReactNode }) {
  const list = Array.isArray(children) ? children : [children];
  const present = list.some(Boolean);
  return (
    <section>
      <h2 className="mb-2 text-[13px] font-semibold uppercase tracking-[0.06em] text-muted">{title}</h2>
      <div className="flex flex-col gap-2">{present ? children : <p className="text-[13px] text-muted">{empty}</p>}</div>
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
  const [supersedeText, setSupersedeText] = useState("");
  const [openSupersede, setOpenSupersede] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const superseded = memory.status === "superseded";
  const strength = Math.max(0, Math.min(1, memory.effective_strength));

  async function togglePin() {
    try {
      await client.setPin(memory.id, !memory.pinned);
      onChanged();
    } catch (caught) {
      onError(errorMessage(caught));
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
      onError(errorMessage(caught));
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
      onError(errorMessage(caught));
    }
  }

  return (
    <article id={`memory-${memory.id}`} className={`card p-4 ${highlight ? "ring-2 ring-accent/40" : ""}`}>
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="pill">{memory.kind}</span>
        <span className="pill">{memory.space}</span>
        <span className="pill">{memory.source_agent}</span>
        {superseded && <span className="pill">{t("memories.superseded")}</span>}
      </div>
      <p className={`mt-2 text-[14px] leading-6 ${superseded ? "text-muted line-through decoration-slate-400" : ""}`}>
        {memory.text}
      </p>
      {memory.superseded_by && (
        <button
          type="button"
          className="mt-1 text-[12px] text-accent"
          onClick={() => document.getElementById(`memory-${memory.superseded_by}`)?.scrollIntoView({ block: "center" })}
        >
          {t("memories.supersededBy", { id: memory.superseded_by })}
        </button>
      )}
      <div className="mt-3">
        <div className="mb-1 flex items-center justify-between gap-2 text-[11px] text-muted">
          <span>{t("memories.strength")}</span>
          <div className="flex items-center gap-1.5">
            <span className="pill text-accent">{t("memories.recalled", { count: memory.access_count })}</span>
            <span>{Math.round(strength * 100)}%</span>
          </div>
        </div>
        <div className="h-1 overflow-hidden rounded-full bg-canvas" aria-hidden>
          <div className="h-full rounded-full bg-accent/80" style={{ width: `${Math.round(strength * 100)}%` }} />
        </div>
      </div>
      {!superseded && (
        <div className="mt-3 flex flex-wrap gap-1.5">
          <button type="button" className="btn-quiet" onClick={() => void togglePin()}>
            {memory.pinned ? <PinOff size={13} strokeWidth={1.5} aria-hidden /> : <Pin size={13} strokeWidth={1.5} aria-hidden />}
            {memory.pinned ? t("common.unpin") : t("common.pin")}
          </button>
          <button type="button" className="btn-quiet" onClick={() => setOpenSupersede((open) => !open)}>
            {t("memories.supersede")}
          </button>
          <button type="button" className="btn-quiet" onClick={() => void remove()}>
            <Trash2 size={13} strokeWidth={1.5} aria-hidden />
            {confirmDelete ? t("common.confirmDelete") : t("common.delete")}
          </button>
        </div>
      )}
      {openSupersede && (
        <form
          className="mt-3 flex flex-col gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            void supersede();
          }}
        >
          <textarea
            aria-label={t("memories.supersedeAria", { id: memory.id })}
            value={supersedeText}
            onChange={(event) => setSupersedeText(event.target.value)}
            placeholder={t("memories.replacement")}
            className="field min-h-[64px]"
          />
          <button type="submit" className="btn-primary self-start">
            {t("memories.supersede")}
          </button>
        </form>
      )}
    </article>
  );
}
