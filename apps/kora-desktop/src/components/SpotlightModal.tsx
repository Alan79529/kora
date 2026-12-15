import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { MemoryHit, SearchHit, SearchMode } from "../api/types";
import { useI18n } from "../i18n";

interface SpotlightModalProps {
  client: KoraClient;
  space: string | null;
  onClose: () => void;
  onOpenNote: (id: string) => void;
  onOpenMemory: (id: string) => void;
}

const MODE_IDS: SearchMode[] = ["hybrid", "bm25", "vector"];

type SpotlightRow =
  | { kind: "note"; hit: SearchHit }
  | { kind: "memory"; hit: MemoryHit };

export function SpotlightModal({ client, space, onClose, onOpenNote, onOpenMemory }: SpotlightModalProps) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [mode, setMode] = useState<SearchMode>("hybrid");
  const [notes, setNotes] = useState<SearchHit[]>([]);
  const [memories, setMemories] = useState<MemoryHit[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const rows = useMemo<SpotlightRow[]>(
    () => [
      ...notes.map((hit) => ({ kind: "note" as const, hit })),
      ...memories.map((hit) => ({ kind: "memory" as const, hit })),
    ],
    [notes, memories],
  );

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setNotes([]);
      setMemories([]);
      setActiveIndex(0);
      setError(null);
      return;
    }
    let cancelled = false;
    const handle = window.setTimeout(() => {
      void (async () => {
        try {
          const [noteResult, memoryResult] = await Promise.all([
            client.search({ q, space: space ?? undefined, mode, limit: 12 }),
            client.recallMemory({ q, space: space ?? undefined, limit: 8 }),
          ]);
          if (cancelled) return;
          setNotes(noteResult.hits);
          setMemories(memoryResult);
          setActiveIndex(0);
          setError(null);
        } catch (caught) {
          if (cancelled) return;
          setError(errorMessage(caught));
        }
      })();
    }, 40);
    return () => {
      cancelled = true;
      window.clearTimeout(handle);
    };
  }, [client, mode, query, space]);

  function choose(row: SpotlightRow | undefined) {
    if (!row) return;
    if (row.kind === "note") onOpenNote(row.hit.doc_id);
    else onOpenMemory(row.hit.memory.id);
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActiveIndex((index) => Math.min(index + 1, Math.max(rows.length - 1, 0)));
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex((index) => Math.max(index - 1, 0));
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      choose(rows[activeIndex]);
    }
  }

  return (
    <div
      className="fixed inset-0 z-40 flex items-start justify-center bg-[rgba(15,23,42,0.28)] px-4 pt-[12vh] backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("spotlight.aria")}
        className="w-full max-w-[640px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_24px_80px_rgba(15,23,42,0.18)]"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onKeyDown}
      >
        <div className="border-b border-line px-4 py-3">
          <input
            ref={inputRef}
            aria-label={t("spotlight.query")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("spotlight.placeholder")}
            className="w-full bg-transparent text-[16px] outline-none placeholder:text-muted"
          />
          <div className="mt-2 flex gap-1.5" role="group" aria-label={t("spotlight.searchMode")}>
            {MODE_IDS.map((id) => (
              <button
                key={id}
                type="button"
                aria-pressed={mode === id}
                onClick={() => setMode(id)}
                className={`rounded-full px-2.5 py-1 text-[12px] ${
                  mode === id ? "bg-accent text-white" : "bg-canvas text-muted"
                }`}
              >
                {t(`spotlight.${id}`)}
              </button>
            ))}
          </div>
        </div>
        <div className="max-h-[420px] overflow-y-auto p-2" role="listbox" aria-label={t("spotlight.results")}>
          {!query.trim() && <p className="px-3 py-6 text-center text-[13px] text-muted">{t("spotlight.hint")}</p>}
          {error && (
            <p role="alert" className="px-3 py-4 text-[13px] text-amber">
              {error}
            </p>
          )}
          {query.trim() && !error && rows.length === 0 && (
            <p className="px-3 py-6 text-center text-[13px] text-muted">{t("spotlight.noMatches")}</p>
          )}
          {notes.length > 0 && <SectionLabel>{t("spotlight.notes")}</SectionLabel>}
          {notes.map((hit, index) => (
            <ResultButton
              key={`note-${hit.doc_id}-${hit.chunk_index}`}
              active={activeIndex === index}
              title={hit.title}
              meta={hit.space}
              detail={hit.snippet}
              onMouseEnter={() => setActiveIndex(index)}
              onClick={() => choose({ kind: "note", hit })}
            />
          ))}
          {memories.length > 0 && <SectionLabel>{t("spotlight.memories")}</SectionLabel>}
          {memories.map((hit, index) => (
            <ResultButton
              key={`memory-${hit.memory.id}`}
              active={activeIndex === notes.length + index}
              title={hit.memory.text}
              meta={`${hit.memory.kind} · ${hit.memory.space}`}
              detail={t("spotlight.score", { score: hit.score.toFixed(2) })}
              onMouseEnter={() => setActiveIndex(notes.length + index)}
              onClick={() => choose({ kind: "memory", hit })}
            />
          ))}
        </div>
        <div className="flex justify-between border-t border-line px-4 py-2 text-[11px] text-muted">
          <span>{t("spotlight.navigate")}</span>
          <span>{t("spotlight.openClose")}</span>
        </div>
      </div>
    </div>
  );
}

function SectionLabel({ children }: { children: string }) {
  return <div className="px-2 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">{children}</div>;
}

function ResultButton({
  active,
  title,
  meta,
  detail,
  onClick,
  onMouseEnter,
}: {
  active: boolean;
  title: string;
  meta: string;
  detail: string;
  onClick: () => void;
  onMouseEnter: () => void;
}) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={active}
      onMouseEnter={onMouseEnter}
      onClick={onClick}
      className={`block w-full rounded-lg px-3 py-2 text-left ${active ? "bg-canvas" : "hover:bg-canvas"}`}
    >
      <div className="truncate text-[13.5px] font-medium">{title}</div>
      <div className="mt-0.5 flex gap-2 text-[12px] text-muted">
        <span className="shrink-0">{meta}</span>
        <span className="truncate">{detail}</span>
      </div>
    </button>
  );
}
