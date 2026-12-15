import { Copy, Eye, Columns2, FolderInput, Globe, Pencil, Plus, Save, Trash2, Upload } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { copyToClipboard, errorMessage, type KoraClient } from "../api/client";
import { pickFolder } from "../api/desktop";
import type { FolderImportReport, NoteBody, NoteDetail, NoteRecord, SpaceSummary } from "../api/types";
import { MarkdownPreview, wikilinkTargets } from "../components/MarkdownPreview";
import { useI18n } from "../i18n";

interface NotesViewProps {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  revision: number;
  jumpNoteId: string | null;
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

export function NotesView({ client, space, spaces, revision, jumpNoteId, onChanged }: NotesViewProps) {
  const { t } = useI18n();
  const [notes, setNotes] = useState<NoteRecord[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<NoteDetail | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [filter, setFilter] = useState("");
  const [tagDraft, setTagDraft] = useState("");
  const [mode, setMode] = useState<EditorMode>("edit");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [copied, setCopied] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [clipOpen, setClipOpen] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  const copyTimer = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    };
  }, []);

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
        if (!cancelled) setError(errorMessage(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, space]);

  useEffect(() => {
    if (!selectedId) {
      setDetail(null);
      return;
    }
    let cancelled = false;
    client
      .getNote(selectedId)
      .then((next) => {
        if (!cancelled) setDetail(next);
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(errorMessage(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, selectedId]);

  useEffect(() => {
    if (!detail) return;
    setDraft((current) => {
      if (current && current.id === detail.meta.id && current.dirty) return current;
      return toDraft(detail);
    });
    setConfirmDelete(false);
    setTagDraft("");
  }, [detail]);

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void save();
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

  async function save() {
    if (!draft || saving) return;
    setSaving(true);
    try {
      const updated = await client.updateNote(draft.id, noteBody(draft));
      setDetail(updated);
      setDraft(toDraft(updated));
      setError(null);
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
    }
  }

  async function copyPrompt() {
    if (!draft) return;
    const prompt = distillPrompt(draft);
    try {
      await copyToClipboard(prompt);
      setCopied(true);
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1400);
    } catch (caught) {
      setError(errorMessage(caught));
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
      const hit = result.hits.find((item) => item.title.toLowerCase() === normalized) ?? result.hits[0];
      if (hit) setSelectedId(hit.doc_id);
      else setError(t("notes.noWikilink", { target }));
    } catch (caught) {
      setError(errorMessage(caught));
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

  return (
    <div className="flex h-full min-h-0">
      <section
        data-testid="note-list"
        className={`flex h-full w-[280px] shrink-0 flex-col border-r border-line ${dragging ? "bg-accent/5" : ""}`}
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
      >
        <div className="flex items-center gap-2 px-3 pb-2 pt-3">
          <input
            aria-label={t("notes.filterNotes")}
            value={filter}
            onChange={(event) => setFilter(event.target.value)}
            placeholder={t("notes.filterPlaceholder")}
            className="field"
          />
        </div>
        <div className="flex flex-wrap gap-1.5 px-3 pb-3">
          <button type="button" onClick={() => void createNote()} className="btn-primary">
            <Plus size={14} strokeWidth={1.5} aria-hidden />
            {t("notes.newNote")}
          </button>
          <button type="button" onClick={() => fileRef.current?.click()} className="btn-quiet">
            <Upload size={14} strokeWidth={1.5} aria-hidden />
            {t("notes.importFile")}
          </button>
          <button type="button" onClick={() => setImportOpen(true)} className="btn-quiet">
            <FolderInput size={14} strokeWidth={1.5} aria-hidden />
            {t("notes.importFolder")}
          </button>
          <button type="button" onClick={() => setClipOpen(true)} className="btn-quiet">
            <Globe size={14} strokeWidth={1.5} aria-hidden />
            {t("notes.clipUrl")}
          </button>
          <input
            ref={fileRef}
            type="file"
            accept=".md,.markdown,.pdf,text/markdown,application/pdf"
            multiple
            className="hidden"
            aria-label={t("notes.importFileAria")}
            onChange={(event) => {
              if (event.target.files) void importFiles(event.target.files);
              event.target.value = "";
            }}
          />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-3">
          {visible.length === 0 && (
            <p className="px-2 py-8 text-center text-[13px] text-muted">
              {dragging ? t("notes.dropFile") : t("notes.noNotes")}
            </p>
          )}
          {visible.map((note) => {
            const title = draft && draft.id === note.id ? draft.title || t("notes.untitled") : note.title;
            const active = note.id === selectedId;
            return (
              <button
                key={note.id}
                type="button"
                onClick={() => setSelectedId(note.id)}
                aria-current={active ? "true" : undefined}
                className={`mb-0.5 block w-full rounded-lg px-2.5 py-2 text-left ${
                  active ? "bg-card shadow-[0_1px_2px_rgba(15,23,42,0.05)]" : "hover:bg-card/70"
                }`}
              >
                <div className="truncate text-[13.5px] font-medium">{title || t("notes.untitled")}</div>
                <div className="mt-0.5 truncate text-[11px] text-muted">
                  {note.space} · {note.updated_at.slice(0, 10)}
                </div>
              </button>
            );
          })}
        </div>
      </section>

      <section data-testid="note-editor" className="flex h-full min-w-0 flex-1 flex-col">
        {!draft && (
          <div className="grid h-full place-items-center px-8 text-center text-muted">
            <div>
              <p className="text-[15px] text-ink">{t("notes.emptyTitle")}</p>
              <p className="mt-1 text-[13px]">{t("notes.emptyHint")}</p>
            </div>
          </div>
        )}
        {draft && (
          <>
            <div className="flex flex-wrap items-center gap-2 border-b border-line px-5 py-2.5">
              <div className="flex rounded-lg border border-line p-0.5" role="group" aria-label={t("notes.editorMode")}>
                <ModeButton current={mode} id="edit" icon={<Pencil size={13} strokeWidth={1.5} aria-hidden />} onClick={setMode}>
                  {t("notes.edit")}
                </ModeButton>
                <ModeButton current={mode} id="split" icon={<Columns2 size={13} strokeWidth={1.5} aria-hidden />} onClick={setMode}>
                  {t("notes.split")}
                </ModeButton>
                <ModeButton current={mode} id="preview" icon={<Eye size={13} strokeWidth={1.5} aria-hidden />} onClick={setMode}>
                  {t("notes.preview")}
                </ModeButton>
              </div>
              <div className="ml-auto flex flex-wrap items-center gap-1.5">
                <button type="button" onClick={() => void copyPrompt()} className="btn-quiet">
                  <Copy size={14} strokeWidth={1.5} aria-hidden />
                  {t("notes.copyDistill")}
                </button>
                {copied && <span role="status" className="text-[12px] text-emerald">{t("common.copied")}</span>}
                <button type="button" onClick={() => void save()} disabled={saving} className="btn-primary">
                  <Save size={14} strokeWidth={1.5} aria-hidden />
                  {t("common.save")}
                </button>
                <button type="button" onClick={() => void removeNote()} className="btn-quiet text-amber">
                  <Trash2 size={14} strokeWidth={1.5} aria-hidden />
                  {confirmDelete ? t("common.confirmDelete") : t("common.delete")}
                </button>
              </div>
            </div>
            {error && (
              <p role="alert" className="px-6 pt-3 text-[13px] text-amber">
                {error}
              </p>
            )}
            <div className={`grid min-h-0 flex-1 ${mode === "split" ? "grid-cols-2" : "grid-cols-1"}`}>
              {mode !== "preview" && (
                <div className="flex min-h-0 flex-col overflow-y-auto px-8 py-6">
                  <input
                    aria-label={t("notes.noteTitle")}
                    value={draft.title}
                    onChange={(event) => update({ title: event.target.value })}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        bodyRef.current?.focus();
                      }
                    }}
                    placeholder={t("notes.untitled")}
                    className="w-full bg-transparent text-[28px] font-semibold tracking-[-0.03em] outline-none placeholder:text-muted"
                  />
                  <div className="mt-4 flex flex-wrap items-center gap-2">
                    <input
                      aria-label={t("notes.noteSpace")}
                      list="kora-note-spaces"
                      value={draft.space}
                      onChange={(event) => update({ space: event.target.value })}
                      className="field max-w-[180px]"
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
                        className="pill"
                        onClick={() => update({ tags: draft.tags.filter((item) => item !== tag) })}
                      >
                        #{tag}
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
                      placeholder={t("notes.addTagPlaceholder")}
                      className="field max-w-[140px]"
                    />
                  </div>
                  {links.length > 0 && (
                    <div className="mt-3 flex flex-wrap gap-1.5">
                      {links.map((target) => (
                        <button key={target} type="button" className="wikilink" onClick={() => void openWikilink(target)}>
                          {target}
                        </button>
                      ))}
                    </div>
                  )}
                  <textarea
                    ref={bodyRef}
                    aria-label={t("notes.noteBody")}
                    value={draft.body}
                    onChange={(event) => update({ body: event.target.value })}
                    placeholder={t("notes.bodyPlaceholder")}
                    className="mt-4 min-h-[320px] flex-1 resize-none bg-transparent text-[15px] leading-7 outline-none placeholder:text-muted"
                  />
                  <p className="pt-2 text-[11px] text-muted">
                    {t("notes.saveHint", { status: draft.dirty ? t("notes.unsaved") : t("notes.saved") })}
                  </p>
                </div>
              )}
              {mode !== "edit" && (
                <div className={`min-h-0 overflow-y-auto px-8 py-6 ${mode === "split" ? "border-l border-line" : ""}`}>
                  <MarkdownPreview markdown={draft.body} onWikilink={(target) => void openWikilink(target)} />
                </div>
              )}
            </div>
          </>
        )}
      </section>
      {importOpen && (
        <ImportFolderModal
          client={client}
          space={space}
          spaces={spaces}
          onClose={() => setImportOpen(false)}
          onImported={() => {
            onChanged();
          }}
        />
      )}
      {clipOpen && (
        <ClipUrlModal
          client={client}
          space={space}
          spaces={spaces}
          onClose={() => setClipOpen(false)}
          onClipped={(note) => {
            setSelectedId(note.meta.id);
            setDetail(note);
            setDraft(toDraft(note));
            setMode("edit");
            setError(null);
            setClipOpen(false);
            onChanged();
          }}
        />
      )}
    </div>
  );
}

function ImportFolderModal({
  client,
  space,
  spaces,
  onClose,
  onImported,
}: {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  onClose: () => void;
  onImported: () => void;
}) {
  const { t } = useI18n();
  const [importPath, setImportPath] = useState("");
  const [spaceOverride, setSpaceOverride] = useState(space ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [report, setReport] = useState<FolderImportReport | null>(null);
  const pathRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    pathRef.current?.focus();
  }, []);

  async function browseFolder() {
    const picked = await pickFolder({
      title: t("notes.browseFolder"),
      defaultPath: importPath || undefined,
    });
    if (picked) setImportPath(picked);
  }

  async function submit() {
    const folder = importPath.trim();
    if (!folder || busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await client.importFolder({
        path: folder,
        space: spaceOverride.trim() || undefined,
      });
      setReport(next);
      onImported();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-40 flex items-start justify-center bg-[rgba(15,23,42,0.28)] px-4 pt-[16vh] backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("notes.importFolderTitle")}
        className="w-full max-w-[460px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_24px_80px_rgba(15,23,42,0.18)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="border-b border-line px-5 py-3">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("notes.importFolderTitle")}</h2>
          <p className="mt-1 text-[12px] leading-5 text-muted">
            {t("notes.importFolderHint")}
          </p>
        </div>
        <form
          className="flex flex-col gap-3 px-5 py-4"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <label className="text-[12px] text-muted">
            {t("notes.folderPath")}
            <div className="mt-1 flex gap-2">
              <input
                ref={pathRef}
                aria-label={t("notes.folderPath")}
                value={importPath}
                onChange={(event) => setImportPath(event.target.value)}
                placeholder="D:\Notes\ObsidianVault"
                className="field"
              />
              <button type="button" className="btn-primary shrink-0" onClick={() => void browseFolder()}>
                {t("notes.browseFolder")}
              </button>
            </div>
          </label>
          <label className="text-[12px] text-muted">
            {t("notes.spaceOverride")}
            <input
              aria-label={t("notes.spaceOverride")}
              list="kora-import-spaces"
              value={spaceOverride}
              onChange={(event) => setSpaceOverride(event.target.value)}
              placeholder={t("notes.spaceOverridePlaceholder")}
              className="field mt-1"
            />
            <datalist id="kora-import-spaces">
              {spaces.map((item) => (
                <option key={item.space} value={item.space} />
              ))}
            </datalist>
          </label>
          {error && (
            <p role="alert" className="text-[13px] text-amber">
              {error}
            </p>
          )}
          {report && (
            <div role="status" data-testid="import-folder-report" className="rounded-xl bg-canvas px-3 py-3 text-[13px]">
              <dl className="grid grid-cols-3 gap-2 text-center">
                <div>
                  <dt className="text-[11px] uppercase tracking-[0.04em] text-muted">{t("notes.imported")}</dt>
                  <dd className="mt-0.5 font-semibold tabular-nums" data-testid="imported">
                    {report.imported}
                  </dd>
                </div>
                <div>
                  <dt className="text-[11px] uppercase tracking-[0.04em] text-muted">{t("notes.skipped")}</dt>
                  <dd className="mt-0.5 font-semibold tabular-nums" data-testid="skipped_unchanged">
                    {report.skipped_unchanged}
                  </dd>
                </div>
                <div>
                  <dt className="text-[11px] uppercase tracking-[0.04em] text-muted">{t("notes.failed")}</dt>
                  <dd className="mt-0.5 font-semibold tabular-nums" data-testid="failed">
                    {report.failed}
                  </dd>
                </div>
              </dl>
              {report.errors.length > 0 && (
                <ul className="mt-2 list-disc pl-4 text-left text-[12px] text-muted">
                  {report.errors.map((item) => (
                    <li key={item}>{item}</li>
                  ))}
                </ul>
              )}
            </div>
          )}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {report ? t("common.done") : t("common.cancel")}
            </button>
            <button type="submit" className="btn-primary" disabled={busy || !importPath.trim()}>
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
  space,
  spaces,
  onClose,
  onClipped,
}: {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  onClose: () => void;
  onClipped: (note: NoteDetail) => void;
}) {
  const { t } = useI18n();
  const [url, setUrl] = useState("");
  const [title, setTitle] = useState("");
  const [spaceOverride, setSpaceOverride] = useState(space ?? "general");
  const [tags, setTags] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const urlRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    urlRef.current?.focus();
  }, []);

  async function submit() {
    const nextUrl = url.trim();
    if (!nextUrl || busy) return;
    setBusy(true);
    setError(null);
    try {
      const clipped = await client.clipUrl({
        url: nextUrl,
        title: title.trim() || undefined,
        space: spaceOverride.trim() || undefined,
        tags: parseTagList(tags),
      });
      onClipped(clipped.note);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-40 flex items-start justify-center bg-[rgba(15,23,42,0.28)] px-4 pt-[16vh] backdrop-blur-[2px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("notes.clipUrlTitle")}
        className="w-full max-w-[460px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_24px_80px_rgba(15,23,42,0.18)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="border-b border-line px-5 py-3">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("notes.clipUrlTitle")}</h2>
          <p className="mt-1 text-[12px] leading-5 text-muted">{t("notes.clipUrlHint")}</p>
        </div>
        <form
          className="flex flex-col gap-3 px-5 py-4"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <label className="text-[12px] text-muted">
            {t("notes.clipUrlField")}
            <input
              ref={urlRef}
              aria-label={t("notes.clipUrlField")}
              value={url}
              onChange={(event) => setUrl(event.target.value)}
              placeholder={t("notes.clipUrlPlaceholder")}
              className="field mt-1"
              inputMode="url"
              autoComplete="url"
            />
          </label>
          <label className="text-[12px] text-muted">
            {t("notes.clipTitle")}
            <input
              aria-label={t("notes.clipTitle")}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
              placeholder={t("notes.clipTitlePlaceholder")}
              className="field mt-1"
            />
          </label>
          <label className="text-[12px] text-muted">
            {t("notes.clipSpace")}
            <input
              aria-label={t("notes.clipSpace")}
              list="kora-clip-spaces"
              value={spaceOverride}
              onChange={(event) => setSpaceOverride(event.target.value)}
              placeholder={t("notes.clipSpace")}
              className="field mt-1"
            />
            <datalist id="kora-clip-spaces">
              {spaces.map((item) => (
                <option key={item.space} value={item.space} />
              ))}
            </datalist>
          </label>
          <label className="text-[12px] text-muted">
            {t("notes.clipTags")}
            <input
              aria-label={t("notes.clipTags")}
              value={tags}
              onChange={(event) => setTags(event.target.value)}
              placeholder={t("notes.clipTagsPlaceholder")}
              className="field mt-1"
            />
          </label>
          {error && (
            <p role="alert" className="text-[13px] text-amber">
              {error}
            </p>
          )}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {t("common.cancel")}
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

function parseTagList(value: string): string[] {
  return value
    .split(/[,，]/)
    .map((item) => item.trim())
    .filter(Boolean);
}

function ModeButton({
  current,
  id,
  icon,
  onClick,
  children,
}: {
  current: EditorMode;
  id: EditorMode;
  icon: ReactNode;
  onClick: (mode: EditorMode) => void;
  children: string;
}) {
  const active = current === id;
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={() => onClick(id)}
      className={`flex items-center gap-1 rounded-md px-2 py-1 text-[12px] ${active ? "bg-canvas text-ink" : "text-muted"}`}
    >
      {icon}
      {children}
    </button>
  );
}

function toDraft(detail: NoteDetail): Draft {
  return {
    id: detail.meta.id,
    title: detail.meta.title,
    body: detail.body,
    space: detail.meta.space,
    tags: detail.meta.tags,
    source: detail.meta.source || "human",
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

export function distillPrompt(draft: Pick<Draft, "id" | "title" | "space">): string {
  const title = draft.title.trim() || "Untitled";
  const space = draft.space.trim() || "general";
  return `Please read Kora note \`${draft.id}\` (\`${title}\`) in space \`${space}\` via \`kora_read_note\`, distill durable personal principles or preferences, check \`kora_recall_memory\` for conflicts, and propose them to my Inbox via \`kora_propose_memory\`.`;
}
