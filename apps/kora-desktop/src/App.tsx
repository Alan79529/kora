import { useCallback, useEffect, useMemo, useState } from "react";
import { defaultApiBaseUrl, errorMessage, KoraClient, resolveApiBaseUrl } from "./api/client";
import { getDesktopInfo } from "./api/desktop";
import type { AsrHealth, DesktopInfo, HealthResponse, MemoryBriefing, SpaceSummary } from "./api/types";
import { OnboardingModal } from "./components/OnboardingModal";
import { Sidebar, type WorkspaceView } from "./components/Sidebar";
import { SpotlightModal } from "./components/SpotlightModal";
import { I18nProvider, isOnboardingDone, useI18n, type ThemeMode } from "./i18n";
import { GraphView } from "./views/GraphView";
import { InboxView } from "./views/InboxView";
import { MemoriesView } from "./views/MemoriesView";
import { NotesView } from "./views/NotesView";
import { SettingsView } from "./views/SettingsView";
import { VoiceView } from "./views/VoiceView";

const THEME_KEY = "kora-theme";

export function App() {
  const [theme, setTheme] = useState<ThemeMode>(() => loadTheme());

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  const persistTheme = useCallback((next: ThemeMode) => {
    setTheme(next);
    try {
      localStorage.setItem(THEME_KEY, next);
    } catch {
      // Persistence is best-effort when storage is blocked.
    }
  }, []);

  return (
    <I18nProvider theme={theme}>
      <AppWorkspace theme={theme} onThemeChange={persistTheme} />
    </I18nProvider>
  );
}

function AppWorkspace({
  theme,
  onThemeChange,
}: {
  theme: ThemeMode;
  onThemeChange: (theme: ThemeMode) => void;
}) {
  const { t } = useI18n();
  const [baseUrl, setBaseUrl] = useState(defaultApiBaseUrl);
  const client = useMemo(() => new KoraClient(baseUrl), [baseUrl]);
  const [view, setView] = useState<WorkspaceView>("notes");
  const [space, setSpace] = useState<string | null>(null);
  const [spotlightOpen, setSpotlightOpen] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(() => !isOnboardingDone());
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [desktopInfo, setDesktopInfo] = useState<DesktopInfo | null>(null);
  const [briefing, setBriefing] = useState<MemoryBriefing | null>(null);
  const [spaces, setSpaces] = useState<SpaceSummary[]>([]);
  const [asr, setAsr] = useState<AsrHealth | null>(null);
  const [jumpNoteId, setJumpNoteId] = useState<string | null>(null);
  const [focusMemoryId, setFocusMemoryId] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    resolveApiBaseUrl().then((url) => {
      if (!cancelled) setBaseUrl(url);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    getDesktopInfo().then((info) => {
      if (!cancelled) setDesktopInfo(info);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      client.getHealth().catch(() => null),
      client.getBriefing({ budget_tokens: 500 }).catch(() => null),
      client.listSpaces().catch(() => [] as SpaceSummary[]),
      client.getAsrHealth().catch(
        (): AsrHealth => ({
          reachable: false,
          asr_server_url: "http://127.0.0.1:8000",
          upstream: null,
        }),
      ),
    ])
      .then(([nextHealth, nextBriefing, nextSpaces, nextAsr]) => {
        if (cancelled) return;
        setHealth(nextHealth);
        setBriefing(nextBriefing);
        setSpaces(nextSpaces.length > 0 ? nextSpaces : (nextHealth?.spaces ?? []));
        setAsr(nextAsr);
        setError(nextHealth ? null : t("app.vaultUnreachable"));
      })
      .catch((caught: unknown) => {
        if (!cancelled) setError(errorMessage(caught));
      });
    return () => {
      cancelled = true;
    };
  }, [client, revision, t]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSpotlightOpen((open) => !open);
      } else if (event.key === "Escape") {
        setSpotlightOpen(false);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const refresh = useCallback(() => {
    setRevision((value) => value + 1);
  }, []);

  function toggleTheme() {
    onThemeChange(theme === "dark" ? "light" : "dark");
  }

  function openNote(id: string) {
    setJumpNoteId(id);
    setView("notes");
    setSpotlightOpen(false);
  }

  function openMemory(id: string) {
    setFocusMemoryId(id);
    setView("memories");
    setSpotlightOpen(false);
  }

  const inboxCount = briefing?.inbox_pending ?? health?.inbox_count ?? 0;

  return (
    <div data-testid="workspace" className="flex h-screen overflow-hidden bg-canvas text-ink">
      <Sidebar
        view={view}
        onViewChange={(next) => {
          setView(next);
          setSpotlightOpen(false);
        }}
        onOpenSpotlight={() => setSpotlightOpen(true)}
        spaces={spaces}
        space={space}
        onSpaceChange={setSpace}
        noteCount={health?.note_count ?? 0}
        inboxCount={inboxCount}
        memoryCount={health?.active_memory_count ?? 0}
        asrReachable={asr ? asr.reachable : null}
        vaultPath={health ? `${health.kora_home} · v${desktopInfo?.version ?? health.version}` : ""}
        theme={theme}
        onToggleTheme={toggleTheme}
      />
      <main className="flex min-h-0 min-w-0 flex-1 flex-col">
        {error && !health && (
          <p role="alert" className="border-b border-line px-5 py-2 text-[12px] text-amber">
            {error}
          </p>
        )}
        <div className="min-h-0 flex-1">
          {view === "notes" && (
            <NotesView
              client={client}
              space={space}
              spaces={spaces}
              revision={revision}
              jumpNoteId={jumpNoteId}
              onChanged={refresh}
            />
          )}
          {view === "inbox" && (
            <InboxView client={client} space={space} revision={revision} onOpenNote={openNote} onChanged={refresh} />
          )}
          {view === "memories" && (
            <MemoriesView
              client={client}
              space={space}
              spaces={spaces}
              revision={revision}
              focusMemoryId={focusMemoryId}
              onSpaceChange={setSpace}
              onChanged={refresh}
            />
          )}
          {view === "graph" && (
            <GraphView
              client={client}
              space={space}
              spaces={spaces}
              revision={revision}
              onSpaceChange={setSpace}
              onOpenNote={openNote}
              onOpenMemory={openMemory}
            />
          )}
          {view === "voice" && (
            <VoiceView
              client={client}
              space={space}
              spaces={spaces}
              onOpenNote={openNote}
              onChanged={refresh}
              onOpenSettings={() => setView("settings")}
            />
          )}
          {view === "settings" && (
            <SettingsView
              client={client}
              health={health}
              desktopInfo={desktopInfo}
              theme={theme}
              onThemeChange={onThemeChange}
              onReopenOnboarding={() => setOnboardingOpen(true)}
              onChanged={refresh}
              onAsrUpdated={refresh}
            />
          )}
        </div>
      </main>
      {spotlightOpen && (
        <SpotlightModal
          client={client}
          space={space}
          onClose={() => setSpotlightOpen(false)}
          onOpenNote={openNote}
          onOpenMemory={openMemory}
        />
      )}
      {onboardingOpen && (
        <OnboardingModal
          client={client}
          desktopInfo={desktopInfo}
          theme={theme}
          onThemeChange={onThemeChange}
          onChanged={refresh}
          onClose={() => setOnboardingOpen(false)}
        />
      )}
    </div>
  );
}

function loadTheme(): ThemeMode {
  try {
    return localStorage.getItem(THEME_KEY) === "dark" ? "dark" : "light";
  } catch {
    return "light";
  }
}

function applyTheme(theme: ThemeMode) {
  document.documentElement.classList.toggle("dark", theme === "dark");
  document.documentElement.style.colorScheme = theme;
}
