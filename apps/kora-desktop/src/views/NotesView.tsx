import {
  Brain,
  Columns2,
  Eye,
  FolderInput,
  Globe,
  Link2,
  Pencil,
  Plus,
  Sparkles,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { KoraClient } from "../api/client";
import { pickFolder } from "../api/desktop";
import type {
  FolderImportReport,
  MemoryKind,
  NoteBody,
  NoteDetail,
  NoteRecord,
  SpaceSummary,
  WikilinkSuggestion,
} from "../api/types";
import { MarkdownPreview, wikilinkTargets } from "../components/MarkdownPreview";
import { formatMemoryKind, formatSpaceName, friendlyError, useI18n } from "../i18n";

interface NotesViewProps {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  revision: number;
  jumpNoteId: string | null;
  onActiveDocChange?: (docId: string | null) => void;
  onChanged: () => void;
}

type EditorMode = "edit" | "split" | "preview";

interface Draft {
  id: string;
  title: string;
  body: string;
  space: string;
  tags: string[];
  source: string;
  dirty: boolean;
}

const MEMORY_KINDS: MemoryKind[] = ["preference", "principle", "conclusion", "profile", "fact"];

export function NotesView({
  client,
  space,
  spaces,
  revision,
  jumpNoteId,
  onActiveDocChange,
  onChanged,
}: NotesViewProps) {
  const { t } = useI18n();
  const [notes, setNotes] = useState<NoteRecord[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<NoteDetail | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [filter, setFilter] = useState("");
  const [tagDraft, setTagDraft] = useState("");
  const [mode, setMode] = useState<EditorMode>("edit");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [clipOpen, setClipOpen] = useState(false);
  const [extractOpen, setExtractOpen] = useState(false);
  const [suggestions, setSuggestions] = useState<WikilinkSuggestion[]>([]);
  const [syncingVoice, setSyncingVoice] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const draftRef = useRef<Draft | null>(null);
  draftRef.current = draft;

  useEffect(() => {
    onActiveDocChange?.(selectedId);
  }, [onActiveDocChange, selectedId]);

  useEffect(() => {
    if (jumpNoteId) setSelectedId(jumpNoteId);
  }, [jumpNoteId]);

  useEffect(() => {
    let cancelled = false;
    client
      .listNotes({ space: space ?? undefined, limit: 200 })
      .then((next) => {
        if (cancelled) return;
        setNotes(next);
        setSelectedId((current) => {
          if (current && next.some((note) => note.id === current)) return current;
          return next[0]?.id ?? null;
        });
        setError(null);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(friendlyError(caught, t));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, space, t]);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    client
      .getNote(selectedId)
      .then((next) => {
        if (!cancelled) setDetail(next);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(friendlyError(caught, t));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, selectedId, t]);

  useEffect(() => {
    if (!detail) return;
    setDraft((current) => {
      if (current && current.id === detail.meta.id && current.dirty) return current;
      return toDraft(detail);
    });
    setConfirmDelete(false);
    setTagDraft("");
    setNotice(null);
  }, [detail]);

  // Debounced autosave (800ms after edits)
  useEffect(() => {
    if (!draft?.dirty || saving) return;
    const timer = window.setTimeout(() => {
      void saveCurrent();
    }, 800);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- intentional debounced trigger on draft change
  }, [draft?.title, draft?.body, draft?.space, draft?.tags, draft?.dirty]);

  // Non-destructive wikilink suggestions (debounced)
  useEffect(() => {
    if (!draft || draft.body.trim().length < 12) {
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      client
        .suggestLinks({ doc_id: draft.id, body: draft.body, limit: 6 })
        .then((next) => {
          if (!cancelled) setSuggestions(next);
        })
        .catch(() => {
          if (!cancelled) setSuggestions([]);
        });
    }, 500);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [client, draft?.id, draft?.body]);

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void saveCurrent();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  });

  const visible = notes.filter((note) => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return true;
    const title = draft && draft.id === note.id ? draft.title : note.title;
    const tags = (draft && draft.id === note.id ? draft.tags : note.tags).join(" ");
    return `${title} ${note.space} ${tags}`.toLowerCase().includes(needle);
  });

  function update(patch: Partial<Draft>) {
    setDraft((current) => (current ? { ...current, ...patch, dirty: true } : current));
  }

  async function saveCurrent() {
    const current = draftRef.current;
    if (!current || saving) return;
    setSaving(true);
    try {
      const updated = await client.updateNote(current.id, noteBody(current));
      setDetail(updated);
      setDraft((latest) =>
        latest && latest.id === updated.meta.id && latest.body === current.body && latest.title === current.title
          ? toDraft(updated)
          : latest,
      );
      setError(null);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSaving(false);
    }
  }

  async function createNote() {
    try {
      const created = await client.createNote({
        title: t("notes.untitled"),
        body: "",
        space: space ?? "general",
        tags: [],
        source: "human",
      });
      setSelectedId(created.meta.id);
      setDetail(created);
      setDraft(toDraft(created));
      setMode("edit");
      setError(null);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function removeNote() {
    if (!draft) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    try {
      await client.deleteNote(draft.id);
      setSelectedId(null);
      setDraft(null);
      setDetail(null);
      setConfirmDelete(false);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function importFiles(files: ArrayLike<File>) {
    const list = Array.from(files);
    if (list.length === 0) return;
    try {
      let last: NoteDetail | null = null;
      for (const file of list) {
        last = await client.importNoteFile({ file, space: space ?? undefined });
      }
      if (last) {
        setSelectedId(last.meta.id);
        setDetail(last);
        setDraft(toDraft(last));
      }
      setError(null);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function openWikilink(target: string) {
    const normalized = target.trim().toLowerCase();
    const local = notes.find(
      (note) => note.id.toLowerCase() === normalized || note.title.toLowerCase() === normalized,
    );
    if (local) {
      setSelectedId(local.id);
      return;
    }
    try {
      const result = await client.search({ q: target, mode: "hybrid", limit: 8 });
      const hit =
        result.hits.find((item) => item.title.toLowerCase() === normalized) ?? result.hits[0];
      if (hit) setSelectedId(hit.doc_id);
      else setError(t("notes.noWikilink", { target }));
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  function applySuggestedLink(term: string) {
    if (!draft) return;
    const nextBody = wrapFirstMention(draft.body, term);
    if (nextBody === draft.body) return;
    update({ body: nextBody });
    setSuggestions((current) => current.filter((item) => item.term !== term));
  }

  async function syncVoiceEdit() {
    if (!detail?.voice_meta || !draft || syncingVoice) return;
    setSyncingVoice(true);
    try {
      if (draft.dirty) await saveCurrent();
      await client.submitAsrFeedback({
        asr_raw: detail.voice_meta.asr_raw,
        user_corrected: draft.body.trim(),
        speaker_profile: detail.voice_meta.speaker_profile || undefined,
        domain: draft.space || undefined,
        prompt_used: detail.voice_meta.prompt_used || undefined,
        doc_id: draft.id,
      });
      await client.markVoiceFeedbackSent(draft.id).catch(() => null);
      setDetail((curr) =>
        curr?.voice_meta
          ? { ...curr, voice_meta: { ...curr.voice_meta, feedback_sent: true } }
          : curr,
      );
      setNotice(t("notes.voiceSynced"));
      setError(null);
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSyncingVoice(false);
    }
  }

  function commitTag() {
    if (!draft) return;
    const next = tagDraft.trim().replace(/^#/, "");
    if (!next || draft.tags.includes(next)) {
      setTagDraft("");
      return;
    }
    update({ tags: [...draft.tags, next] });
    setTagDraft("");
  }

  const links = draft ? wikilinkTargets(draft.body) : [];
  const backlinks = detail?.backlinks ?? [];
  const showVoiceDiffBanner = Boolean(
    detail?.voice_meta &&
      !detail.voice_meta.feedback_sent &&
      draft &&
      draft.body.trim() !== detail.voice_meta.asr_raw.trim() &&
      draft.body.trim().length > 0,
  );

  return (
    <div className="flex h-full min-w-0 bg-canvas">
      <section
        aria-label={t("sidebar.notes")}
        onDragOver={(event) => {
          event.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={(event) => {
          event.preventDefault();
          setDragging(false);
          void importFiles(event.dataTransfer.files);
        }}
        className={`flex h-full w-[280px] shrink-0 flex-col border-r border-line bg-surface ${
          dragging ? "ring-2 ring-inset ring-accent" : ""
        }`}
      >
        <div className="flex flex-col gap-2 border-b border-line p-3">
          <div className="flex items-center gap-1.5">
            <input
              aria-label={t("notes.filterPlaceholder")}
              value={filter}
              onChange={(event) => setFilter(event.target.value)}
              placeholder={t("notes.filterPlaceholder")}
              className="field py-1.5 text-[12.5px]"
            />
            <button
              type="button"
              aria-label={t("notes.newNote")}
              title={t("notes.newNote")}
              onClick={() => void createNote()}
              className="btn-primary h-[32px] w-[32px] shrink-0 px-0"
            >
              <Plus size={15} strokeWidth={2} aria-hidden />
            </button>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => fileRef.current?.click()}
              className="flex h-[28px] flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-lg border border-line bg-card px-1.5 text-[11.5px] font-medium text-muted hover:text-ink"
            >
              <Upload size={12} strokeWidth={1.6} className="shrink-0" aria-hidden />
              {t("notes.importFile")}
            </button>
            <button
              type="button"
              onClick={() => setImportOpen(true)}
              className="flex h-[28px] flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-lg border border-line bg-card px-1.5 text-[11.5px] font-medium text-muted hover:text-ink"
            >
              <FolderInput size={12} strokeWidth={1.6} className="shrink-0" aria-hidden />
              {t("notes.importFolder")}
            </button>
            <button
              type="button"
              onClick={() => setClipOpen(true)}
              title={t("notes.clipUrl")}
              aria-label={t("notes.clipUrl")}
              className="btn-icon h-[28px] w-[28px] shrink-0 border border-line bg-card"
            >
              <Globe size={12.5} strokeWidth={1.6} aria-hidden />
            </button>
            <input
              ref={fileRef}
              type="file"
              accept=".md,.markdown,.txt,.pdf"
              multiple
              className="hidden"
              aria-label={t("notes.importFileAria")}
              onChange={(event) => {
                if (event.target.files) void importFiles(event.target.files);
                event.target.value = "";
              }}
            />
          </div>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto p-2">
          {visible.length === 0 && (
            <p className="px-3 py-10 text-center text-[12.5px] text-muted">{t("notes.noNotes")}</p>
          )}
          {visible.map((note) => {
            const active = note.id === selectedId;
            return (
              <button
                key={note.id}
                type="button"
                aria-current={active ? "true" : undefined}
                onClick={() => setSelectedId(note.id)}
                className={`mb-1 block w-full rounded-[10px] px-3 py-2.5 text-left transition-colors ${
                  active
                    ? "bg-accent/12 text-ink"
                    : "hover:bg-sidebar/80"
                }`}
              >
                <div className={`truncate text-[13.5px] font-medium ${active ? "text-accent" : "text-ink"}`}>
                  {note.title || t("notes.untitled")}
                </div>
                <div className="mt-1 flex items-center gap-1.5 text-[11.5px] text-subtle">
                  <span>{formatShortDate(note.updated_at)}</span>
                  <span>·</span>
                  <span className="truncate">{formatSpaceName(note.space, t)}</span>
                </div>
              </button>
            );
          })}
        </div>
      </section>

      <section className="flex min-w-0 flex-1 flex-col bg-canvas">
        {!draft ? (
          <div className="grid flex-1 place-items-center p-10 text-center">
            <div className="max-w-sm">
              <p className="text-[16px] font-medium text-ink">{t("notes.emptyTitle")}</p>
              <p className="mt-1.5 text-[13px] leading-6 text-muted">{t("notes.emptyHint")}</p>
              <button type="button" className="btn-primary mt-4" onClick={() => void createNote()}>
                <Plus size={14} strokeWidth={2} aria-hidden />
                {t("notes.newNote")}
              </button>
            </div>
          </div>
        ) : (
          <>
            <header className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-6 py-2.5">
              <div className="seg-control" role="group" aria-label={t("notes.editorMode")}>
                <ModeButton active={mode === "edit"} onClick={() => setMode("edit")}>
                  <Pencil size={12.5} strokeWidth={1.6} aria-hidden />
                  {t("notes.edit")}
                </ModeButton>
                <ModeButton active={mode === "split"} onClick={() => setMode("split")}>
                  <Columns2 size={12.5} strokeWidth={1.6} aria-hidden />
                  {t("notes.split")}
                </ModeButton>
                <ModeButton active={mode === "preview"} onClick={() => setMode("preview")}>
                  <Eye size={12.5} strokeWidth={1.6} aria-hidden />
                  {t("notes.preview")}
                </ModeButton>
              </div>

              <div className="flex items-center gap-1.5">
                <span className="mr-1 text-[11.5px] text-subtle">
                  {saving ? t("common.saving") : draft.dirty ? t("notes.unsaved") : t("notes.saved")}
                </span>
                <button
                  type="button"
                  className="btn-quiet"
                  onClick={() => setExtractOpen(true)}
                >
                  <Brain size={13.5} strokeWidth={1.65} aria-hidden />
                  {t("notes.extractMemory")}
                </button>
                <button
                  type="button"
                  className={`btn-icon ${confirmDelete ? "w-auto px-2 text-[11.5px] text-amber" : ""}`}
                  aria-label={confirmDelete ? t("common.confirmDelete") : t("common.delete")}
                  title={confirmDelete ? t("common.confirmDelete") : t("common.delete")}
                  onClick={() => void removeNote()}
                >
                  <Trash2 size={14} strokeWidth={1.65} aria-hidden />
                  {confirmDelete && <span className="ml-1">{t("common.confirmDelete")}</span>}
                </button>
              </div>
            </header>

            {error && (
              <div role="alert" className="border-b border-line bg-amber/10 px-6 py-2 text-[12.5px] text-amber">
                {error}
              </div>
            )}
            {notice && (
              <div role="status" className="border-b border-line bg-emerald/10 px-6 py-2 text-[12.5px] text-emerald">
                {notice}
              </div>
            )}

            {showVoiceDiffBanner && (
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line bg-accent/[0.06] px-6 py-2 text-[12.5px]">
                <span className="text-ink">{t("notes.voiceEditedHint")}</span>
                <button
                  type="button"
                  disabled={syncingVoice}
                  onClick={() => void syncVoiceEdit()}
                  className="font-medium text-accent hover:underline"
                >
                  {t("notes.voiceSyncFeedback")}
                </button>
              </div>
            )}

            <div className="mx-auto flex w-full max-w-[820px] flex-col px-7 pt-5 pb-3">
              <input
                aria-label={t("notes.noteTitle")}
                value={draft.title}
                onChange={(event) => update({ title: event.target.value })}
                placeholder={t("notes.untitled")}
                className="w-full bg-transparent text-[25px] font-semibold tracking-[-0.03em] outline-none placeholder:text-subtle"
              />
              <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                <input
                  aria-label={t("notes.noteSpace")}
                  list="kora-note-spaces"
                  value={draft.space === "general" ? "" : draft.space}
                  placeholder={formatSpaceName("general", t)}
                  onChange={(event) => update({ space: event.target.value.trim() || "general" })}
                  className="w-[128px] rounded-full border border-line bg-surface px-2.5 py-0.5 text-[11.5px] text-muted outline-none placeholder:text-muted focus:border-accent/50"
                />
                <datalist id="kora-note-spaces">
                  {spaces.map((item) => (
                    <option key={item.space} value={item.space} />
                  ))}
                </datalist>
                {draft.tags.map((tag) => (
                  <button
                    key={tag}
                    type="button"
                    onClick={() => update({ tags: draft.tags.filter((item) => item !== tag) })}
                    className="pill hover:text-ink"
                    title={t("common.delete")}
                  >
                    #{tag} ×
                  </button>
                ))}
                <input
                  aria-label={t("notes.addTag")}
                  value={tagDraft}
                  onChange={(event) => setTagDraft(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === ",") {
                      event.preventDefault();
                      commitTag();
                    }
                  }}
                  onBlur={commitTag}
                  placeholder={t("notes.addTagPlaceholder")}
                  className="w-[82px] bg-transparent px-1 py-0.5 text-[12px] text-muted outline-none placeholder:text-subtle"
                />
              </div>
            </div>

            <div className="flex min-h-0 flex-1 overflow-hidden">
              {(mode === "edit" || mode === "split") && (
                <div className="flex min-h-0 min-w-0 flex-1 justify-center overflow-y-auto px-7 py-2">
                  <textarea
                    aria-label={t("notes.noteBody")}
                    value={draft.body}
                    onChange={(event) => update({ body: event.target.value })}
                    placeholder={t("notes.bodyPlaceholder")}
                    className="min-h-full w-full max-w-[820px] resize-none bg-transparent text-[14.5px] leading-[1.78] text-ink outline-none placeholder:text-subtle"
                  />
                </div>
              )}
              {(mode === "preview" || mode === "split") && (
                <div
                  className={`min-h-0 min-w-0 flex-1 overflow-y-auto px-7 py-2 ${
                    mode === "split" ? "border-l border-line" : ""
                  }`}
                >
                  <div className="mx-auto max-w-[820px]">
                    <MarkdownPreview markdown={draft.body} onWikilink={(target) => void openWikilink(target)} />
                  </div>
                </div>
              )}
            </div>

            {(suggestions.length > 0 || links.length > 0 || backlinks.length > 0) && (
              <footer className="flex flex-col gap-2 border-t border-line bg-surface/65 px-7 py-2.5 text-[12px]">
                {suggestions.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Sparkles size={12.5} strokeWidth={1.7} className="text-accent" aria-hidden />
                    <span className="text-muted">{t("notes.suggestedLinks")}</span>
                    {suggestions.map((item) => (
                      <button
                        key={item.term}
                        type="button"
                        onClick={() => applySuggestedLink(item.term)}
                        className="rounded-full border border-accent/25 bg-accent/8 px-2.5 py-0.5 text-[11.5px] font-medium text-accent hover:bg-accent/15"
                      >
                        + {item.term}
                      </button>
                    ))}
                  </div>
                )}
                {(links.length > 0 || backlinks.length > 0) && (
                  <div className="flex flex-wrap items-center gap-2 text-muted">
                    {links.map((target) => (
                      <button
                        key={`out-${target}`}
                        type="button"
                        className="wikilink"
                        onClick={() => void openWikilink(target)}
                      >
                        [[{target}]]
                      </button>
                    ))}
                    {backlinks.length > 0 && (
                      <span className="ml-auto flex flex-wrap items-center gap-1.5">
                        <Link2 size={12} strokeWidth={1.6} aria-hidden />
                        <span>{t("notes.backlinks")}</span>
                        {backlinks.map((ref) => (
                          <button
                            key={ref.doc_id}
                            type="button"
                            className="wikilink"
                            onClick={() => setSelectedId(ref.doc_id)}
                          >
                            {ref.title}
                          </button>
                        ))}
                      </span>
                    )}
                  </div>
                )}
              </footer>
            )}
          </>
        )}
      </section>

      {importOpen && (
        <ImportFolderModal
          client={client}
          defaultSpace={space ?? ""}
          onClose={() => setImportOpen(false)}
          onImported={() => onChanged()}
        />
      )}
      {clipOpen && (
        <ClipUrlModal
          client={client}
          defaultSpace={space ?? "general"}
          onClose={() => setClipOpen(false)}
          onClipped={(note) => {
            setSelectedId(note.meta.id);
            setDetail(note);
            setDraft(toDraft(note));
            onChanged();
          }}
        />
      )}
      {extractOpen && draft && (
        <ExtractMemoryModal
          client={client}
          docId={draft.id}
          defaultSpace={draft.space || "general"}
          defaultText={draft.title}
          onClose={() => setExtractOpen(false)}
          onSaved={() => {
            setExtractOpen(false);
            setNotice(t("notes.extractMemorySaved"));
            onChanged();
          }}
        />
      )}
    </div>
  );
}

function ModeButton({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className="seg-item"
    >
      {children}
    </button>
  );
}

function ExtractMemoryModal({
  client,
  docId,
  defaultSpace,
  defaultText,
  onClose,
  onSaved,
}: {
  client: KoraClient;
  docId: string;
  defaultSpace: string;
  defaultText: string;
  onClose: () => void;
  onSaved: () => void;
}) {
  const { t } = useI18n();
  const [text, setText] = useState(defaultText);
  const [kind, setKind] = useState<MemoryKind>("conclusion");
  const [pinned, setPinned] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      await client.createMemory({
        text: text.trim(),
        kind,
        space: defaultSpace,
        source_agent: "human",
        source_doc_ids: [docId],
        pinned,
      });
      onSaved();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.28)] px-4 backdrop-blur-[6px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("notes.extractMemoryTitle")}
        className="w-full max-w-[480px] rounded-2xl border border-line bg-card p-5 shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 className="text-[16px] font-semibold tracking-[-0.02em]">
              {t("notes.extractMemoryTitle")}
            </h2>
            <p className="mt-1 text-[12.5px] text-muted">{t("notes.extractMemoryHint")}</p>
          </div>
          <button type="button" aria-label={t("common.close")} className="btn-icon" onClick={onClose}>
            <X size={15} strokeWidth={1.7} aria-hidden />
          </button>
        </div>
        <form
          className="mt-4 flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <textarea
            aria-label={t("memories.newMemory")}
            value={text}
            autoFocus
            onChange={(event) => setText(event.target.value)}
            className="field min-h-[84px] resize-y leading-6"
          />
          <div className="flex flex-wrap items-center gap-3">
            <select
              aria-label={t("memories.memoryKind")}
              value={kind}
              onChange={(event) => setKind(event.target.value as MemoryKind)}
              className="field w-auto min-w-[132px]"
            >
              {MEMORY_KINDS.map((item) => (
                <option key={item} value={item}>
                  {formatMemoryKind(item, t)}
                </option>
              ))}
            </select>
            <label className="inline-flex items-center gap-1.5 text-[12.5px] text-muted">
              <input
                type="checkbox"
                checked={pinned}
                onChange={(event) => setPinned(event.target.checked)}
              />
              {t("memories.pinnedLabel")}
            </label>
          </div>
          {error && <p role="alert" className="text-[12.5px] text-amber">{error}</p>}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={busy || !text.trim()}>
              {t("memories.addMemorySubmit")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

function ImportFolderModal({
  client,
  defaultSpace,
  onClose,
  onImported,
}: {
  client: KoraClient;
  defaultSpace: string;
  onClose: () => void;
  onImported: () => void;
}) {
  const { t } = useI18n();
  const [path, setPath] = useState("");
  const [spaceOverride, setSpaceOverride] = useState(defaultSpace);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<FolderImportReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function browse() {
    const picked = await pickFolder({ title: t("notes.importFolderTitle") });
    if (picked) setPath(picked);
  }

  async function submit() {
    if (!path.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await client.importFolder({
        path: path.trim(),
        space: spaceOverride.trim() || undefined,
      });
      setReport(next);
      onImported();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.28)] px-4 backdrop-blur-[6px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("notes.importFolderTitle")}
        className="w-full max-w-[480px] rounded-2xl border border-line bg-card p-5 shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <h2 className="text-[16px] font-semibold tracking-[-0.02em]">{t("notes.importFolderTitle")}</h2>
        <p className="mt-1 text-[12.5px] leading-5 text-muted">{t("notes.importFolderHint")}</p>
        <form
          className="mt-4 flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <label className="text-[12px] text-muted">
            {t("notes.folderPath")}
            <div className="mt-1 flex gap-2">
              <input
                aria-label={t("notes.folderPath")}
                className="field"
                value={path}
                onChange={(event) => setPath(event.target.value)}
                placeholder="D:\notes"
              />
              <button type="button" className="btn-quiet shrink-0" onClick={() => void browse()}>
                {t("notes.browseFolder")}
              </button>
            </div>
          </label>
          <label className="text-[12px] text-muted">
            {t("notes.spaceOverride")}
            <input
              aria-label={t("notes.spaceOverride")}
              className="field mt-1"
              value={spaceOverride}
              onChange={(event) => setSpaceOverride(event.target.value)}
              placeholder={t("notes.spaceOverridePlaceholder")}
            />
          </label>
          {error && <p role="alert" className="text-[12.5px] text-amber">{error}</p>}
          {report && (
            <div role="status" className="rounded-xl bg-surface px-3.5 py-2.5 text-[12.5px]">
              <div className="flex flex-wrap gap-3 font-medium">
                <span className="text-emerald">{t("notes.imported")} {report.imported}</span>
                <span className="text-muted">{t("notes.skipped")} {report.skipped_unchanged}</span>
                {report.failed > 0 && (
                  <span className="text-amber">{t("notes.failed")} {report.failed}</span>
                )}
              </div>
            </div>
          )}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {report ? t("common.done") : t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={busy || !path.trim()}>
              {busy ? t("notes.importing") : t("notes.import")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

function ClipUrlModal({
  client,
  defaultSpace,
  onClose,
  onClipped,
}: {
  client: KoraClient;
  defaultSpace: string;
  onClose: () => void;
  onClipped: (note: NoteDetail) => void;
}) {
  const { t } = useI18n();
  const [url, setUrl] = useState("");
  const [title, setTitle] = useState("");
  const [space, setSpace] = useState(defaultSpace);
  const [tags, setTags] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (!url.trim() || busy) return;
    setBusy(true);
    setError(null);
    setStatus(null);
    try {
      const response = await client.clipUrl({
        url: url.trim(),
        title: title.trim() || undefined,
        space: space.trim() || undefined,
        tags: tags
          .split(",")
          .map((tag) => tag.trim())
          .filter(Boolean),
      });
      setStatus(t("notes.clipSaved", { title: response.title }));
      onClipped(response.note);
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.28)] px-4 backdrop-blur-[6px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("notes.clipUrlTitle")}
        className="w-full max-w-[480px] rounded-2xl border border-line bg-card p-5 shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <h2 className="text-[16px] font-semibold tracking-[-0.02em]">{t("notes.clipUrlTitle")}</h2>
        <p className="mt-1 text-[12.5px] leading-5 text-muted">{t("notes.clipUrlHint")}</p>
        <form
          className="mt-4 flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <label className="text-[12px] text-muted">
            {t("notes.clipUrlField")}
            <input
              aria-label={t("notes.clipUrlField")}
              className="field mt-1"
              value={url}
              autoFocus
              onChange={(event) => setUrl(event.target.value)}
              placeholder={t("notes.clipUrlPlaceholder")}
            />
          </label>
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="text-[12px] text-muted">
              {t("notes.clipTitle")}
              <input
                aria-label={t("notes.clipTitle")}
                className="field mt-1"
                value={title}
                onChange={(event) => setTitle(event.target.value)}
                placeholder={t("notes.clipTitlePlaceholder")}
              />
            </label>
            <label className="text-[12px] text-muted">
              {t("notes.clipSpace")}
              <input
                aria-label={t("notes.clipSpace")}
                className="field mt-1"
                value={space}
                onChange={(event) => setSpace(event.target.value)}
              />
            </label>
          </div>
          <label className="text-[12px] text-muted">
            {t("notes.clipTags")}
            <input
              aria-label={t("notes.clipTags")}
              className="field mt-1"
              value={tags}
              onChange={(event) => setTags(event.target.value)}
              placeholder={t("notes.clipTagsPlaceholder")}
            />
          </label>
          {error && <p role="alert" className="text-[12.5px] text-amber">{error}</p>}
          {status && <p role="status" className="text-[12.5px] text-emerald">{status}</p>}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {status ? t("common.done") : t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={busy || !url.trim()}>
              {busy ? t("notes.clipping") : t("notes.clipSubmit")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

function toDraft(detail: NoteDetail): Draft {
  return {
    id: detail.meta.id,
    title: detail.meta.title,
    body: detail.body,
    space: detail.meta.space,
    tags: detail.meta.tags,
    source: detail.meta.source,
    dirty: false,
  };
}

function noteBody(draft: Draft): NoteBody {
  return {
    title: draft.title.trim() || "Untitled",
    body: draft.body,
    space: draft.space.trim() || "general",
    tags: draft.tags,
    source: draft.source || "human",
  };
}

function formatShortDate(iso: string): string {
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) return iso.slice(0, 10);
  const date = new Date(parsed);
  return `${date.getMonth() + 1}/${date.getDate()}`;
}

function wrapFirstMention(body: string, term: string): string {
  if (!term.trim()) return body;
  const escaped = term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const isAscii = /^[\x20-\x7e]+$/.test(term);
  const pattern = isAscii ? new RegExp(`(?<![\\w\\[])(${escaped})(?![\\w\\]])`, "i") : new RegExp(`(${escaped})`);
  return body.replace(pattern, "[[$1]]");
}
