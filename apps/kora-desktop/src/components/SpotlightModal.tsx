import { Brain, FileText, HelpCircle, Mic, Plus, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { KoraClient } from "../api/client";
import type { MemoryHit, SearchHit } from "../api/types";
import { formatMemoryKind, formatSpaceName, friendlyError, useI18n } from "../i18n";

interface SpotlightModalProps {
  client: KoraClient;
  space: string | null;
  onClose: () => void;
  onOpenNote: (id: string) => void;
  onOpenMemory: (id: string) => void;
  onQuickAction?: (action: "new-note" | "new-memory" | "voice" | "guide") => void;
}

type QuickActionId = "new-note" | "new-memory" | "voice" | "guide";

type SpotlightRow =
  | { kind: "note"; hit: SearchHit }
  | { kind: "memory"; hit: MemoryHit }
  | { kind: "action"; id: QuickActionId; label: string; icon: ReactNode };

export function SpotlightModal({
  client,
  space,
  onClose,
  onOpenNote,
  onOpenMemory,
  onQuickAction,
}: SpotlightModalProps) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [notes, setNotes] = useState<SearchHit[]>([]);
  const [memories, setMemories] = useState<MemoryHit[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const quickActions = useMemo<Extract<SpotlightRow, { kind: "action" }>[]>(
    () =>
      onQuickAction
        ? [
            {
              kind: "action",
              id: "new-note",
              label: t("spotlight.actionNewNote"),
              icon: <Plus size={14} strokeWidth={1.7} aria-hidden />,
            },
            {
              kind: "action",
              id: "new-memory",
              label: t("spotlight.actionNewMemory"),
              icon: <Brain size={14} strokeWidth={1.7} aria-hidden />,
            },
            {
              kind: "action",
              id: "voice",
              label: t("spotlight.actionVoice"),
              icon: <Mic size={14} strokeWidth={1.7} aria-hidden />,
            },
            {
              kind: "action",
              id: "guide",
              label: t("spotlight.actionGuide"),
              icon: <HelpCircle size={14} strokeWidth={1.7} aria-hidden />,
            },
          ]
        : [],
    [onQuickAction, t],
  );

  const trimmed = query.trim();

  const rows = useMemo<SpotlightRow[]>(() => {
    if (!trimmed) return quickActions;
    return [
      ...notes.map((hit) => ({ kind: "note" as const, hit })),
      ...memories.map((hit) => ({ kind: "memory" as const, hit })),
    ];
  }, [memories, notes, quickActions, trimmed]);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    if (!trimmed) {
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
          const result = await client.find({
            q: trimmed,
            scope: "all",
            space: space ?? undefined,
            limit: 10,
          });
          if (cancelled) return;
          setNotes(result.notes ?? []);
          setMemories(result.memories ?? []);
          setActiveIndex(0);
          setError(null);
        } catch (caught) {
          if (cancelled) return;
          // Graceful fallback if older mock client only implements search/recallMemory.
          try {
            const [noteResult, memoryResult] = await Promise.all([
              client.search({ q: trimmed, space: space ?? undefined, mode: "hybrid", limit: 10 }),
              client.recallMemory({ q: trimmed, space: space ?? undefined, limit: 6 }),
            ]);
            if (cancelled) return;
            setNotes(noteResult.hits);
            setMemories(memoryResult);
            setActiveIndex(0);
            setError(null);
          } catch (fallbackCaught) {
            if (!cancelled) setError(friendlyError(fallbackCaught ?? caught, t));
          }
        }
      })();
    }, 60);
    return () => {
      cancelled = true;
      window.clearTimeout(handle);
    };
  }, [client, space, t, trimmed]);

  function choose(row: SpotlightRow | undefined) {
    if (!row) return;
    if (row.kind === "note") onOpenNote(row.hit.doc_id);
    else if (row.kind === "memory") onOpenMemory(row.hit.memory.id);
    else onQuickAction?.(row.id);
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
      className="fixed inset-0 z-50 flex items-start justify-center bg-[rgba(0,0,0,0.28)] px-4 pt-[13vh] backdrop-blur-[6px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("spotlight.aria")}
        className="w-full max-w-[600px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onKeyDown}
      >
        <div className="flex items-center gap-3 border-b border-line px-4 py-3.5">
          <Search size={17} strokeWidth={1.7} className="shrink-0 text-muted" aria-hidden />
          <input
            ref={inputRef}
            aria-label={t("spotlight.query")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("spotlight.placeholder")}
            className="w-full bg-transparent text-[15.5px] outline-none placeholder:text-subtle"
          />
          {space && <span className="pill shrink-0">{formatSpaceName(space, t)}</span>}
        </div>
        <div className="max-h-[420px] overflow-y-auto p-2" role="listbox" aria-label={t("spotlight.results")}>
          {!trimmed && quickActions.length === 0 && (
            <p className="px-3 py-8 text-center text-[13px] text-muted">{t("spotlight.hint")}</p>
          )}
          {!trimmed && quickActions.length > 0 && (
            <>
              <SectionLabel>{t("spotlight.actions")}</SectionLabel>
              {quickActions.map((action, index) => (
                <button
                  key={action.id}
                  type="button"
                  role="option"
                  aria-selected={activeIndex === index}
                  onMouseEnter={() => setActiveIndex(index)}
                  onClick={() => choose(action)}
                  className={`flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[13.5px] ${
                    activeIndex === index ? "bg-accent/12 text-accent" : "hover:bg-sidebar"
                  }`}
                >
                  {action.icon}
                  <span className="font-medium">{action.label}</span>
                </button>
              ))}
            </>
          )}
          {error && (
            <p role="alert" className="px-3 py-4 text-[13px] text-amber">
              {error}
            </p>
          )}
          {trimmed && !error && rows.length === 0 && (
            <p className="px-3 py-8 text-center text-[13px] text-muted">{t("spotlight.noMatches")}</p>
          )}
          {notes.length > 0 && <SectionLabel>{t("spotlight.notes")}</SectionLabel>}
          {notes.map((hit, index) => (
            <ResultButton
              key={`note-${hit.doc_id}-${hit.chunk_index}`}
              active={activeIndex === index}
              icon={<FileText size={14} strokeWidth={1.6} aria-hidden />}
              title={hit.title}
              meta={
                hit.heading
                  ? `${formatSpaceName(hit.space, t)} · ${hit.heading}`
                  : formatSpaceName(hit.space, t)
              }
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
              icon={<Brain size={14} strokeWidth={1.6} aria-hidden />}
              title={hit.memory.text}
              meta={`${formatMemoryKind(hit.memory.kind, t)} · ${formatSpaceName(hit.memory.space, t)}`}
              onMouseEnter={() => setActiveIndex(notes.length + index)}
              onClick={() => choose({ kind: "memory", hit })}
            />
          ))}
        </div>
        <div className="flex justify-between border-t border-line bg-surface px-4 py-2 text-[11px] text-subtle">
          <span>{t("spotlight.navigate")}</span>
          <span>{t("spotlight.openClose")}</span>
        </div>
      </div>
    </div>
  );
}

function SectionLabel({ children }: { children: string }) {
  return (
    <div className="px-2.5 pb-1 pt-2 text-[11px] font-semibold tracking-[0.03em] text-subtle">
      {children}
    </div>
  );
}

function ResultButton({
  active,
  icon,
  title,
  meta,
  detail,
  onClick,
  onMouseEnter,
}: {
  active: boolean;
  icon: ReactNode;
  title: string;
  meta: string;
  detail?: string;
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
      className={`flex w-full items-start gap-2.5 rounded-xl px-3 py-2 text-left ${
        active ? "bg-accent/12" : "hover:bg-sidebar"
      }`}
    >
      <span className={`mt-0.5 shrink-0 ${active ? "text-accent" : "text-muted"}`}>{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[13.5px] font-medium text-ink">{title}</span>
        <span className="mt-0.5 flex items-center gap-2 text-[12px] text-muted">
          <span className="shrink-0">{meta}</span>
          {detail && <span className="truncate text-subtle">{detail}</span>}
        </span>
      </span>
    </button>
  );
}
