import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { InboxItem } from "../api/types";
import { useI18n } from "../i18n";

interface InboxViewProps {
  client: KoraClient;
  space: string | null;
  revision: number;
  onOpenNote: (id: string) => void;
  onChanged: () => void;
}

export function InboxView({ client, space, revision, onOpenNote, onChanged }: InboxViewProps) {
  const { t } = useI18n();
  const [items, setItems] = useState<InboxItem[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    client
      .listInbox(space ?? undefined)
      .then((next) => {
        if (cancelled) return;
        setItems(next);
        setError(null);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(errorMessage(caught));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, space]);

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <header className="mx-auto flex max-w-3xl flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-[26px] font-semibold tracking-[-0.03em]">{t("inbox.title")}</h1>
          <p className="mt-1 max-w-2xl text-[13.5px] leading-6 text-muted">
            {t("inbox.subtitleBefore")} <code>kora_propose_memory</code>
            {t("inbox.subtitleAfter")}
          </p>
        </div>
        <button type="button" className="btn-quiet" onClick={onChanged}>
          <RefreshCw size={13} strokeWidth={1.5} aria-hidden />
          {t("common.refresh")}
        </button>
      </header>
      {error && (
        <p role="alert" className="mx-auto mt-4 max-w-3xl text-[13px] text-amber">
          {error}
        </p>
      )}
      <div className="mx-auto mt-6 flex max-w-3xl flex-col gap-4">
        {loading && items.length === 0 && <p className="text-[13px] text-muted">{t("inbox.loading")}</p>}
        {!loading && items.length === 0 && (
          <div className="card px-6 py-10 text-center">
            <p className="text-[15px] font-medium">{t("inbox.emptyTitle")}</p>
            <p className="mx-auto mt-2 max-w-md text-[13px] leading-6 text-muted">
              {t("inbox.emptyBefore")} <code>kora_read_note</code>
              {t("inbox.emptyMid")} <code>kora_recall_memory</code>
              {t("inbox.emptyAfter")}
            </p>
          </div>
        )}
        {items.map((item) => (
          <InboxCard
            key={item.memory.id}
            client={client}
            item={item}
            onOpenNote={onOpenNote}
            onChanged={onChanged}
            onError={setError}
          />
        ))}
      </div>
    </div>
  );
}

function InboxCard({
  client,
  item,
  onOpenNote,
  onChanged,
  onError,
}: {
  client: KoraClient;
  item: InboxItem;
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
      onError(errorMessage(caught));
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
      onError(errorMessage(caught));
    } finally {
      setPending(false);
    }
  }

  return (
    <article className="card p-4">
      <div className="flex flex-wrap items-center gap-1.5">
        <AgentPill agent={item.memory.source_agent} />
        <span className="pill">{item.memory.kind}</span>
        <span className="pill">{item.memory.space}</span>
      </div>
      <label className="mt-3 block text-[12px] text-muted" htmlFor={`inbox-${item.memory.id}`}>
        {t("inbox.memoryText")}
      </label>
      <textarea
        id={`inbox-${item.memory.id}`}
        value={text}
        onChange={(event) => setText(event.target.value)}
        className="field mt-1 min-h-[88px] resize-y leading-6"
      />
      {item.memory.source_doc_ids.length > 0 && (
        <div className="mt-3 flex flex-wrap items-center gap-1.5">
          <span className="text-[12px] text-muted">{t("inbox.sources")}</span>
          {item.memory.source_doc_ids.map((id) => (
            <button key={id} type="button" className="wikilink" onClick={() => onOpenNote(id)}>
              {id}
            </button>
          ))}
        </div>
      )}
      <label className="mt-3 inline-flex items-center gap-2 text-[13px]">
        <input type="checkbox" checked={pinned} onChange={(event) => setPinned(event.target.checked)} />
        {t("common.pin")}
      </label>
      {item.conflict_candidates.length > 0 && (
        <div className="mt-4 rounded-xl border border-line bg-canvas px-3 py-3">
          <h2 className="text-[13px] font-semibold">{t("inbox.conflicts")}</h2>
          <div className="mt-2 flex flex-col gap-2">
            {item.conflict_candidates.map((candidate) => (
              <label key={candidate.memory.id} className="flex items-start gap-2 text-[13px] leading-5">
                <input
                  type="radio"
                  name={`conflict-${item.memory.id}`}
                  checked={selectedId === candidate.memory.id}
                  onChange={() => setSelectedId(candidate.memory.id)}
                />
                <span className="min-w-0 flex-1">
                  {candidate.memory.text}
                  <span className="ml-2 text-[12px] font-semibold text-amber">{similarityPercent(candidate.similarity)}</span>
                </span>
              </label>
            ))}
          </div>
        </div>
      )}
      <div className="mt-4 flex flex-wrap gap-2">
        {item.conflict_candidates.length > 0 && (
          <button
            type="button"
            className="btn-primary"
            disabled={pending || !selectedId}
            onClick={() => void approve(selectedId)}
          >
            {t("inbox.approveSupersede")}
          </button>
        )}
        <button type="button" className="btn-quiet" disabled={pending} onClick={() => void approve()}>
          {t("inbox.approveNew")}
        </button>
        <button type="button" className="btn-quiet" disabled={pending} onClick={() => void reject()}>
          {t("inbox.reject")}
        </button>
      </div>
    </article>
  );
}

function AgentPill({ agent }: { agent: string }) {
  const tone =
    agent === "cursor"
      ? "text-accent"
      : agent === "antigravity"
        ? "text-amber"
        : agent === "voice"
          ? "text-emerald"
          : "text-muted";
  return <span className={`pill ${tone}`}>{agent}</span>;
}

function similarityPercent(similarity: number): string {
  const value = similarity <= 1 ? similarity * 100 : similarity;
  return `${Math.round(value)}%`;
}
