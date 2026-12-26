import {
  Brain,
  FileText,
  HelpCircle,
  Mic,
  Moon,
  Network,
  Plus,
  Search,
  Settings,
  Sun,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import type { SpaceSummary } from "../api/types";
import { formatSpaceName, useI18n } from "../i18n";

export type WorkspaceView = "notes" | "memories" | "graph" | "voice" | "settings";

interface SidebarProps {
  view: WorkspaceView;
  onViewChange: (view: WorkspaceView) => void;
  onOpenSpotlight: () => void;
  onOpenGuide: () => void;
  spaces: SpaceSummary[];
  space: string | null;
  onSpaceChange: (space: string | null) => void;
  noteCount: number;
  inboxCount: number;
  memoryCount: number;
  asrReachable: boolean | null;
  theme: "light" | "dark";
  onToggleTheme: () => void;
}

export function Sidebar({
  view,
  onViewChange,
  onOpenSpotlight,
  onOpenGuide,
  spaces,
  space,
  onSpaceChange,
  noteCount,
  inboxCount,
  memoryCount,
  asrReachable,
  theme,
  onToggleTheme,
}: SidebarProps) {
  const { t } = useI18n();
  const [spaceDraft, setSpaceDraft] = useState("");
  const [addingSpace, setAddingSpace] = useState(false);

  return (
    <aside
      data-testid="sidebar"
      className="flex h-full w-[228px] shrink-0 flex-col border-r border-line bg-sidebar select-none"
    >
      <div className="px-3 pb-2 pt-3.5">
        <div className="mb-3 flex items-center gap-2.5 px-1">
          <KoraMark />
          <span className="text-[15px] font-semibold tracking-[-0.025em]">Kora</span>
        </div>
        <button
          type="button"
          onClick={onOpenSpotlight}
          aria-label={t("sidebar.searchAria")}
          className="flex w-full items-center gap-2 rounded-[9px] border border-line bg-card/85 px-2.5 py-1.5 text-left text-[12.5px] text-muted hover:bg-card"
        >
          <Search size={13.5} strokeWidth={1.7} aria-hidden />
          <span className="flex-1">{t("sidebar.search")}</span>
          <kbd>Ctrl K</kbd>
        </button>
      </div>

      <nav aria-label="Primary" className="mt-1.5 flex flex-col gap-0.5 px-2">
        <NavButton
          current={view === "notes"}
          label={t("sidebar.notesLabel", { count: noteCount })}
          icon={<FileText size={15} strokeWidth={1.65} aria-hidden />}
          onClick={() => onViewChange("notes")}
          count={noteCount}
        >
          {t("sidebar.notes")}
        </NavButton>
        <NavButton
          current={view === "memories"}
          label={
            inboxCount > 0
              ? t("sidebar.memoriesPendingLabel", { count: inboxCount })
              : t("sidebar.memoriesLabel", { count: memoryCount })
          }
          icon={<Brain size={15} strokeWidth={1.65} aria-hidden />}
          onClick={() => onViewChange("memories")}
          badge={inboxCount}
          count={inboxCount === 0 ? memoryCount : undefined}
        >
          {t("sidebar.memories")}
        </NavButton>
        <NavButton
          current={view === "graph"}
          label={t("sidebar.graph")}
          icon={<Network size={15} strokeWidth={1.65} aria-hidden />}
          onClick={() => onViewChange("graph")}
        >
          {t("sidebar.graph")}
        </NavButton>
        <NavButton
          current={view === "voice"}
          label={t("sidebar.voice")}
          icon={<Mic size={15} strokeWidth={1.65} aria-hidden />}
          onClick={() => onViewChange("voice")}
          dot={asrReachable}
          dotLabel={asrReachable ? t("sidebar.asrReachable") : t("sidebar.asrUnreachable")}
        >
          {t("sidebar.voice")}
        </NavButton>
      </nav>

      <div className="mt-5 min-h-0 flex-1 overflow-y-auto px-2">
        <div className="mb-1 flex items-center justify-between px-2">
          <span className="text-[11px] font-semibold tracking-[0.04em] text-subtle">
            {t("sidebar.spaces")}
          </span>
          <button
            type="button"
            aria-label={t("sidebar.addSpace")}
            aria-expanded={addingSpace}
            onClick={() => setAddingSpace((open) => !open)}
            className="grid h-5 w-5 place-items-center rounded-md text-muted hover:bg-card hover:text-ink"
          >
            <Plus size={13} strokeWidth={1.8} aria-hidden />
          </button>
        </div>
        {addingSpace && (
          <form
            className="mb-2 px-1"
            onSubmit={(event) => {
              event.preventDefault();
              const next = spaceDraft.trim();
              onSpaceChange(next || null);
              setSpaceDraft("");
              setAddingSpace(false);
            }}
          >
            <input
              aria-label={t("sidebar.addSpace")}
              className="field py-1 text-[12.5px]"
              value={spaceDraft}
              autoFocus
              placeholder={t("sidebar.spacePlaceholder")}
              onChange={(event) => setSpaceDraft(event.target.value)}
            />
          </form>
        )}
        <SpaceButton active={space === null} onClick={() => onSpaceChange(null)}>
          {t("sidebar.allSpaces")}
        </SpaceButton>
        {spaces.map((item) => (
          <SpaceButton
            key={item.space}
            active={space === item.space}
            count={item.note_count}
            onClick={() => onSpaceChange(item.space)}
          >
            {formatSpaceName(item.space, t)}
          </SpaceButton>
        ))}
      </div>

      <footer className="flex items-center gap-1 border-t border-line px-2 py-2.5">
        <button
          type="button"
          onClick={onOpenGuide}
          className="flex flex-1 items-center gap-2 rounded-lg px-2 py-1.5 text-[12.5px] text-muted hover:bg-card/80 hover:text-ink"
        >
          <HelpCircle size={14.5} strokeWidth={1.65} aria-hidden />
          <span>{t("sidebar.guide")}</span>
        </button>
        <button
          type="button"
          aria-label={t("sidebar.settings")}
          aria-current={view === "settings" ? "page" : undefined}
          onClick={() => onViewChange("settings")}
          className={`btn-icon ${view === "settings" ? "bg-card text-ink shadow-xs" : ""}`}
          title={t("sidebar.settings")}
        >
          <Settings size={15} strokeWidth={1.65} aria-hidden />
        </button>
        <button
          type="button"
          onClick={onToggleTheme}
          aria-label={theme === "dark" ? t("sidebar.switchToLight") : t("sidebar.switchToDark")}
          title={theme === "dark" ? t("sidebar.lightMode") : t("sidebar.darkMode")}
          className="btn-icon"
        >
          {theme === "dark" ? (
            <Sun size={15} strokeWidth={1.65} aria-hidden />
          ) : (
            <Moon size={15} strokeWidth={1.65} aria-hidden />
          )}
        </button>
      </footer>
    </aside>
  );
}

function KoraMark() {
  return (
    <span
      className="grid h-[24px] w-[24px] shrink-0 place-items-center rounded-[7px] bg-accent text-[12.5px] font-bold text-white shadow-[0_1px_3px_rgba(0,0,0,0.12)]"
      aria-hidden
    >
      K
    </span>
  );
}

function NavButton({
  current,
  label,
  icon,
  count,
  badge,
  dot,
  dotLabel,
  onClick,
  children,
}: {
  current: boolean;
  label: string;
  icon: ReactNode;
  count?: number;
  badge?: number;
  dot?: boolean | null;
  dotLabel?: string;
  onClick: () => void;
  children: string;
}) {
  return (
    <button
      type="button"
      className="nav-item"
      aria-label={label}
      aria-current={current ? "page" : undefined}
      onClick={onClick}
    >
      <span className={current ? "text-accent" : "text-muted"}>{icon}</span>
      <span className="flex-1 truncate">{children}</span>
      {badge !== undefined && badge > 0 && (
        <span
          data-testid="inbox-badge"
          className="min-w-[18px] rounded-full bg-accent px-1.5 py-0.2 text-center text-[11px] font-semibold leading-[18px] text-white"
        >
          {badge}
        </span>
      )}
      {count !== undefined && count > 0 && (
        <span className="text-[11.5px] tabular-nums text-subtle">{count}</span>
      )}
      {dot !== undefined && dot !== null && (
        <span
          title={dotLabel}
          className={`h-1.5 w-1.5 rounded-full ${dot ? "bg-emerald" : "bg-subtle/40"}`}
        />
      )}
    </button>
  );
}

function SpaceButton({
  active,
  count,
  onClick,
  children,
}: {
  active: boolean;
  count?: number;
  onClick: () => void;
  children: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className={`nav-item ${active ? "bg-card/90 font-medium shadow-[0_1px_2px_rgba(0,0,0,0.04)]" : "text-muted"}`}
    >
      <span className="flex-1 truncate">{children}</span>
      {count !== undefined && <span className="text-[11.5px] tabular-nums text-subtle">{count}</span>}
    </button>
  );
}
