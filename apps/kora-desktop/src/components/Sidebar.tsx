import { Brain, FileText, Inbox, Mic, Moon, Network, Search, Sun } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { SpaceSummary } from "../api/types";

export type WorkspaceView = "notes" | "inbox" | "memories" | "graph" | "voice";

interface SidebarProps {
  view: WorkspaceView;
  onViewChange: (view: WorkspaceView) => void;
  onOpenSpotlight: () => void;
  spaces: SpaceSummary[];
  space: string | null;
  onSpaceChange: (space: string | null) => void;
  noteCount: number;
  inboxCount: number;
  memoryCount: number;
  asrReachable: boolean | null;
  vaultPath: string;
  theme: "light" | "dark";
  onToggleTheme: () => void;
}

export function Sidebar({
  view,
  onViewChange,
  onOpenSpotlight,
  spaces,
  space,
  onSpaceChange,
  noteCount,
  inboxCount,
  memoryCount,
  asrReachable,
  vaultPath,
  theme,
  onToggleTheme,
}: SidebarProps) {
  const [spaceDraft, setSpaceDraft] = useState("");
  const [addingSpace, setAddingSpace] = useState(false);

  return (
    <aside
      data-testid="sidebar"
      className="flex h-full w-[236px] shrink-0 flex-col border-r border-line bg-sidebar"
    >
      <div className="px-3 pb-2 pt-4" data-tauri-drag-region>
        <div className="flex items-center gap-2.5 px-1">
          <KoraMark />
          <div className="min-w-0">
            <div className="text-[15px] font-semibold tracking-[-0.03em]">Kora</div>
            <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted">
              <span
                className={`h-1.5 w-1.5 rounded-full ${vaultPath ? "bg-emerald" : "bg-slate-400"}`}
                aria-hidden
              />
              Local
            </div>
          </div>
        </div>
        <button
          type="button"
          onClick={onOpenSpotlight}
          aria-label="Search, Ctrl+K"
          className="mt-4 flex w-full items-center gap-2 rounded-lg border border-line bg-card px-2.5 py-1.5 text-left text-[13px] text-muted shadow-[0_1px_1px_rgba(15,23,42,0.03)]"
        >
          <Search size={14} strokeWidth={1.5} aria-hidden />
          <span className="flex-1">Search</span>
          <kbd>Ctrl K</kbd>
        </button>
      </div>

      <nav aria-label="Primary" className="mt-2 flex flex-col gap-0.5 px-2">
        <NavButton
          current={view === "notes"}
          label={`All Notes, ${noteCount}`}
          icon={<FileText size={15} strokeWidth={1.5} aria-hidden />}
          onClick={() => onViewChange("notes")}
          count={noteCount}
        >
          All Notes
        </NavButton>
        <NavButton
          current={view === "inbox"}
          label={`Memory Inbox, ${inboxCount} pending`}
          icon={<Inbox size={15} strokeWidth={1.5} aria-hidden />}
          onClick={() => onViewChange("inbox")}
          badge={inboxCount}
        >
          Memory Inbox
        </NavButton>
        <NavButton
          current={view === "memories"}
          label={`Memories, ${memoryCount}`}
          icon={<Brain size={15} strokeWidth={1.5} aria-hidden />}
          onClick={() => onViewChange("memories")}
          count={memoryCount}
        >
          Memories
        </NavButton>
        <NavButton
          current={view === "graph"}
          label="Knowledge Graph"
          icon={<Network size={15} strokeWidth={1.5} aria-hidden />}
          onClick={() => onViewChange("graph")}
        >
          Knowledge Graph
        </NavButton>
        <NavButton
          current={view === "voice"}
          label="Voice Capture"
          icon={<Mic size={15} strokeWidth={1.5} aria-hidden />}
          onClick={() => onViewChange("voice")}
          dot={asrReachable}
          dotLabel={asrReachable ? "Local ASR reachable" : "Local ASR unreachable"}
        >
          Voice Capture
        </NavButton>
      </nav>

      <div className="mt-5 min-h-0 flex-1 overflow-y-auto px-2">
        <div className="mb-1 flex items-center justify-between px-2">
          <span className="text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">Spaces</span>
          <button
            type="button"
            aria-label="Filter by space"
            aria-expanded={addingSpace}
            onClick={() => setAddingSpace((open) => !open)}
            className="grid h-5 w-5 place-items-center rounded-md text-muted hover:bg-card hover:text-ink"
          >
            +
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
              aria-label="Space filter"
              className="field"
              value={spaceDraft}
              placeholder="Filter a space"
              onChange={(event) => setSpaceDraft(event.target.value)}
            />
          </form>
        )}
        <SpaceButton active={space === null} onClick={() => onSpaceChange(null)}>
          All spaces
        </SpaceButton>
        {spaces.map((item) => (
          <SpaceButton
            key={item.space}
            active={space === item.space}
            count={item.note_count}
            onClick={() => onSpaceChange(item.space)}
          >
            {item.space}
          </SpaceButton>
        ))}
      </div>

      <footer className="border-t border-line px-3 py-3">
        <button
          type="button"
          onClick={onToggleTheme}
          aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
          className="mb-2 flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-[13px] text-muted hover:bg-card hover:text-ink"
        >
          {theme === "dark" ? <Sun size={14} strokeWidth={1.5} aria-hidden /> : <Moon size={14} strokeWidth={1.5} aria-hidden />}
          {theme === "dark" ? "Light mode" : "Dark mode"}
        </button>
        <p className="truncate px-2 text-[11px] text-muted" title={vaultPath || "Local vault"}>
          {vaultPath || "Local vault"}
        </p>
      </footer>
    </aside>
  );
}

export function SpaceFilterBar({
  spaces,
  space,
  onSpaceChange,
}: {
  spaces: SpaceSummary[];
  space: string | null;
  onSpaceChange: (space: string | null) => void;
}) {
  return (
    <div className="flex flex-wrap gap-1.5" role="toolbar" aria-label="Space filter">
      <FilterChip active={space === null} onClick={() => onSpaceChange(null)}>
        All
      </FilterChip>
      {spaces.map((item) => (
        <FilterChip key={item.space} active={space === item.space} onClick={() => onSpaceChange(item.space)}>
          {item.space}
        </FilterChip>
      ))}
    </div>
  );
}

function FilterChip({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className={`rounded-full border px-2.5 py-1 text-[12px] ${
        active ? "border-accent bg-accent text-white" : "border-line bg-card text-muted"
      }`}
    >
      {children}
    </button>
  );
}

function SpaceButton({
  active,
  onClick,
  count,
  children,
}: {
  active: boolean;
  onClick: () => void;
  count?: number;
  children: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      className={`flex w-full items-center gap-2 rounded-md px-2 py-1 text-left text-[12.5px] ${
        active ? "bg-card font-medium text-ink" : "text-muted hover:bg-card/70 hover:text-ink"
      }`}
    >
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {count !== undefined && <span className="text-[11px] tabular-nums">{count}</span>}
    </button>
  );
}

function NavButton({
  current,
  label,
  icon,
  onClick,
  children,
  count,
  badge,
  dot,
  dotLabel,
}: {
  current: boolean;
  label: string;
  icon: ReactNode;
  onClick: () => void;
  children: string;
  count?: number;
  badge?: number;
  dot?: boolean | null;
  dotLabel?: string;
}) {
  return (
    <button
      type="button"
      aria-current={current ? "page" : undefined}
      aria-label={label}
      onClick={onClick}
      className="nav-item"
    >
      <span className="text-muted">{icon}</span>
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {dot !== undefined && (
        <span
          title={dotLabel}
          className={`h-1.5 w-1.5 rounded-full ${dot ? "bg-emerald" : "bg-slate-400"}`}
          aria-hidden
        />
      )}
      {badge !== undefined && badge > 0 && (
        <span className="min-w-5 rounded-full bg-accent px-1.5 text-center text-[11px] font-semibold tabular-nums text-white">
          {badge}
        </span>
      )}
      {count !== undefined && (badge === undefined || badge <= 0) && (
        <span className="text-[11px] tabular-nums text-muted">{count}</span>
      )}
    </button>
  );
}

function KoraMark() {
  return (
    <svg viewBox="0 0 32 32" aria-hidden className="h-7 w-7 shrink-0">
      <rect width="32" height="32" rx="8" fill="#4F46E5" />
      <path
        fill="white"
        d="M10 8.5h2.2v6.1l6.2-6.1H21l-6.6 6.3L21.4 23.5h-2.7l-5.5-6.4v6.4H10V8.5z"
      />
    </svg>
  );
}
