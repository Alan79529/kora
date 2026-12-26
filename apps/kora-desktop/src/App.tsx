import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { defaultApiBaseUrl, KoraClient, resolveApiBaseUrl } from "./api/client";
import { getDesktopInfo } from "./api/desktop";
import type { AsrHealth, DesktopInfo, HealthResponse, SpaceSummary } from "./api/types";
import { OnboardingModal } from "./components/OnboardingModal";
import { Sidebar, type WorkspaceView } from "./components/Sidebar";
import { SpotlightModal } from "./components/SpotlightModal";
import { TitleBar } from "./components/TitleBar";
import { friendlyError, I18nProvider, isOnboardingDone, useI18n, type ThemeMode } from "./i18n";
import { GraphView } from "./views/GraphView";
import { MemoriesView } from "./views/MemoriesView";
import { NotesView } from "./views/NotesView";
import { SettingsView } from "./views/SettingsView";
import { VoiceView } from "./views/VoiceView";

const THEME_KEY = "kora-theme";
const STARTUP_RETRY_MS = 400;
const STARTUP_TIMEOUT_MS = 15_000;
const INDEXING_POLL_MS = 2_000;
const INDEXING_WATCH_TICKS = 6;
const HEALTH_SYNC_MS = 4_000;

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
  const [activeDocId, setActiveDocId] = useState<string | null>(null);
  const [spotlightOpen, setSpotlightOpen] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(() => !isOnboardingDone());
  const [openAddMemory, setOpenAddMemory] = useState(false);
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [desktopInfo, setDesktopInfo] = useState<DesktopInfo | null>(null);
  const [spaces, setSpaces] = useState<SpaceSummary[]>([]);
  const [asr, setAsr] = useState<AsrHealth | null>(null);
  const [jumpNoteId, setJumpNoteId] = useState<string | null>(null);
  const [focusMemoryId, setFocusMemoryId] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const hasConnected = useRef(false);
  const lastFingerprintRef = useRef<string | null>(null);
  const lastCountsRef = useRef<HealthCounts | null>(null);

  const refresh = useCallback(() => {
    setRevision((value) => value + 1);
  }, []);

  const rememberHealth = useCallback((next: HealthResponse) => {
    lastFingerprintRef.current = next.state_fingerprint ?? null;
    lastCountsRef.current = {
      note_count: next.note_count,
      inbox_count: next.inbox_count,
      active_memory_count: next.active_memory_count,
    };
  }, []);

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
    hasConnected.current = false;
  }, [client]);

  useEffect(() => {
    let cancelled = false;
    const startedAt = Date.now();
    let retryTimer: ReturnType<typeof setTimeout> | undefined;

    const load = async () => {
      try {
        const nextHealth = await client.getHealth();
        if (cancelled) return;
        hasConnected.current = true;
        rememberHealth(nextHealth);
        setHealth(nextHealth);
        setError(null);
        const [nextSpaces, nextAsr] = await Promise.all([
          client.listSpaces().catch(() => [] as SpaceSummary[]),
          client.getAsrHealth().catch(
            (): AsrHealth => ({
              reachable: false,
              asr_server_url: "http://127.0.0.1:18000",
              upstream: null,
            }),
          ),
        ]);
        if (cancelled) return;
        setSpaces(nextSpaces.length > 0 ? nextSpaces : (nextHealth.spaces ?? []));
        setAsr(nextAsr);
      } catch (caught: unknown) {
        if (cancelled) return;
        const canRetry = !hasConnected.current && Date.now() - startedAt < STARTUP_TIMEOUT_MS;
        if (canRetry) {
          retryTimer = setTimeout(() => {
            void load();
          }, STARTUP_RETRY_MS);
          return;
        }
        setError(
          hasConnected.current ? friendlyError(caught, t) : t("app.vaultUnreachable"),
        );
        if (!hasConnected.current) setHealth(null);
      }
    };

    void load();
    return () => {
      cancelled = true;
      if (retryTimer) clearTimeout(retryTimer);
    };
  }, [client, rememberHealth, revision, t]);

  useEffect(() => {
    if (!health?.indexing?.active) return;
    const timer = window.setInterval(() => {
      void client
        .getHealth()
        .then((next) => {
          rememberHealth(next);
          setHealth(next);
          if (!next.indexing?.active) {
            refresh();
          }
        })
        .catch(() => {
          // Ignore transient poll errors.
        });
    }, INDEXING_POLL_MS);
    return () => window.clearInterval(timer);
  }, [client, health?.indexing?.active, refresh, rememberHealth]);

  useEffect(() => {
    if (revision === 0) return;
    let cancelled = false;
    let remaining = INDEXING_WATCH_TICKS;
    const timer = window.setInterval(() => {
      void client
        .getHealth()
        .then((next) => {
          if (cancelled) return;
          rememberHealth(next);
          setHealth(next);
          if (next.indexing?.active) {
            remaining = 0;
            window.clearInterval(timer);
            return;
          }
          remaining -= 1;
          if (remaining <= 0) window.clearInterval(timer);
        })
        .catch(() => {
          remaining -= 1;
          if (remaining <= 0) window.clearInterval(timer);
        });
    }, INDEXING_POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [client, rememberHealth, revision]);

  const checkLiveSync = useCallback(() => {
    if (!hasConnected.current) return;
    if (typeof document !== "undefined" && document.hidden) return;
    void client
      .getHealth()
      .then((next) => {
        const changed = hasExternalStateChange(
          lastFingerprintRef.current,
          lastCountsRef.current,
          next,
        );
        rememberHealth(next);
        setHealth(next);
        if (next.spaces && next.spaces.length > 0) {
          setSpaces(next.spaces);
        }
        if (changed) {
          refresh();
        }
      })
      .catch(() => {
        // Ignore transient sync misses.
      });
  }, [client, refresh, rememberHealth]);

  useEffect(() => {
    const timer = window.setInterval(() => {
      checkLiveSync();
    }, HEALTH_SYNC_MS);
    const onFocus = () => checkLiveSync();
    const onVisibility = () => {
      if (!document.hidden) checkLiveSync();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [checkLiveSync]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSpotlightOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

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

  async function handleQuickAction(action: "new-note" | "new-memory" | "voice" | "guide") {
    setSpotlightOpen(false);
    if (action === "voice") {
      setView("voice");
      return;
    }
    if (action === "guide") {
      setOnboardingOpen(true);
      return;
    }
    if (action === "new-memory") {
      setOpenAddMemory(true);
      setView("memories");
      return;
    }
    try {
      const created = await client.createNote({
        title: t("notes.untitled"),
        body: "",
        space: space ?? "general",
        tags: [],
        source: "human",
      });
      setJumpNoteId(created.meta.id);
      setView("notes");
      refresh();
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  const inboxCount = health?.inbox_count ?? 0;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-canvas text-ink">
      <TitleBar />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <Sidebar
          view={view}
          onViewChange={setView}
          onOpenSpotlight={() => setSpotlightOpen(true)}
          onOpenGuide={() => setOnboardingOpen(true)}
          spaces={spaces}
          space={space}
          onSpaceChange={setSpace}
          noteCount={health?.note_count ?? 0}
          inboxCount={inboxCount}
          memoryCount={health?.active_memory_count ?? 0}
          asrReachable={asr ? asr.reachable : null}
          theme={theme}
          onToggleTheme={() => onThemeChange(theme === "dark" ? "light" : "dark")}
        />
        <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {!health && !error && (
            <div
              role="status"
              data-testid="startup-banner"
              className="flex items-center gap-2 border-b border-line bg-surface px-6 py-2 text-[12px] text-muted"
            >
              <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-accent" aria-hidden />
              <span>{t("app.startingVault")}</span>
            </div>
          )}
          {health?.indexing?.active && (
            <div
              role="status"
              data-testid="indexing-banner"
              className="flex items-center gap-2 border-b border-line bg-surface px-6 py-2 text-[12px] text-muted"
            >
              <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-accent" aria-hidden />
              <span>
                {t("app.indexingProgress", {
                  completed: health.indexing.completed,
                  total: health.indexing.total,
                })}
              </span>
            </div>
          )}
          {error && (
            <div
              role="alert"
              className="border-b border-line bg-amber/10 px-6 py-2 text-[12.5px] text-amber"
            >
              {error}
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-hidden">
            {view === "notes" && (
              <NotesView
                client={client}
                space={space}
                spaces={spaces}
                revision={revision}
                jumpNoteId={jumpNoteId}
                onActiveDocChange={setActiveDocId}
                onChanged={refresh}
              />
            )}
            {view === "memories" && (
              <MemoriesView
                client={client}
                space={space}
                revision={revision}
                focusMemoryId={focusMemoryId}
                initialOpenAdd={openAddMemory}
                onConsumeOpenAdd={() => setOpenAddMemory(false)}
                onOpenNote={openNote}
                onChanged={refresh}
              />
            )}
            {view === "graph" && (
              <GraphView
                client={client}
                space={space}
                revision={revision}
                onOpenNote={openNote}
                onOpenMemory={openMemory}
              />
            )}
            {view === "voice" && (
              <VoiceView
                client={client}
                space={space}
                activeDocId={activeDocId}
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
      </div>
      {spotlightOpen && (
        <SpotlightModal
          client={client}
          space={space}
          onClose={() => setSpotlightOpen(false)}
          onOpenNote={openNote}
          onOpenMemory={openMemory}
          onQuickAction={(action) => void handleQuickAction(action)}
        />
      )}
      {onboardingOpen && (
        <OnboardingModal
          client={client}
          desktopInfo={desktopInfo}
          onChanged={refresh}
          onClose={() => setOnboardingOpen(false)}
        />
      )}
    </div>
  );
}

interface HealthCounts {
  note_count: number;
  inbox_count: number;
  active_memory_count: number;
}

function hasExternalStateChange(
  previousFingerprint: string | null,
  previousCounts: HealthCounts | null,
  next: HealthResponse,
): boolean {
  if (next.state_fingerprint) {
    return previousFingerprint !== null && previousFingerprint !== next.state_fingerprint;
  }
  if (!previousCounts) return false;
  return (
    previousCounts.note_count !== next.note_count ||
    previousCounts.inbox_count !== next.inbox_count ||
    previousCounts.active_memory_count !== next.active_memory_count
  );
}

function loadTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Fall back to system preference.
  }
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    return "dark";
  }
  return "light";
}

function applyTheme(theme: ThemeMode) {
  document.documentElement.classList.toggle("dark", theme === "dark");
}
