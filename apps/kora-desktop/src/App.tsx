import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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
        const [nextBriefing, nextSpaces, nextAsr] = await Promise.all([
          client.getBriefing({ budget_tokens: 500 }).catch(() => null),
          client.listSpaces().catch(() => [] as SpaceSummary[]),
          client.getAsrHealth().catch(
            (): AsrHealth => ({
              reachable: false,
              asr_server_url: "http://127.0.0.1:8000",
              upstream: null,
            }),
          ),
        ]);
        if (cancelled) return;
        setBriefing(nextBriefing);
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
          hasConnected.current
            ? errorMessage(caught) || t("app.vaultUnreachable")
            : t("app.vaultUnreachable"),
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
          // Keep the last successful snapshot while the poll misses.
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

  const healthReady = health !== null;
  useEffect(() => {
    if (!healthReady) return;
    let cancelled = false;
    let inFlight = false;
    let queued = false;

    const syncIfChanged = async () => {
      if (cancelled) return;
      if (inFlight) {
        queued = true;
        return;
      }
      inFlight = true;
      try {
        const nextHealth = await client.getHealth();
        if (cancelled) return;
        if (vaultNeedsRefresh(nextHealth, lastFingerprintRef.current, lastCountsRef.current)) {
          rememberHealth(nextHealth);
          setHealth(nextHealth);
          refresh();
        }
      } catch {
        // Keep the last successful snapshot while a quiet poll misses.
      } finally {
        inFlight = false;
        if (queued && !cancelled) {
          queued = false;
          void syncIfChanged();
        }
      }
    };

    const onFocus = () => {
      void syncIfChanged();
    };
    const onVisibility = () => {
      if (document.visibilityState === "visible") void syncIfChanged();
    };

    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      void syncIfChanged();
    }, HEALTH_SYNC_MS);

    return () => {
      cancelled = true;
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearInterval(timer);
    };
  }, [client, healthReady, rememberHealth, refresh]);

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
        {!health && !error && (
          <p
            data-testid="startup-banner"
            role="status"
            className="border-b border-line px-5 py-2 text-[12px] text-muted"
          >
            {t("app.startingVault")}
          </p>
        )}
        {error && !health && (
          <p role="alert" className="border-b border-line px-5 py-2 text-[12px] text-amber">
            {error}
          </p>
        )}
        {health?.indexing?.active && (
          <p
            data-testid="indexing-banner"
            role="status"
            className="border-b border-line px-5 py-1 text-[11px] text-muted"
          >
            {t("app.indexingProgress", {
              completed: health.indexing.completed,
              total: health.indexing.total,
            })}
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

interface HealthCounts {
  note_count: number;
  inbox_count: number;
  active_memory_count: number;
}

function vaultNeedsRefresh(
  next: HealthResponse,
  fingerprint: string | null,
  counts: HealthCounts | null,
): boolean {
  if ((next.state_fingerprint ?? null) !== fingerprint) return true;
  if (!counts) return false;
  return (
    next.note_count !== counts.note_count ||
    next.inbox_count !== counts.inbox_count ||
    next.active_memory_count !== counts.active_memory_count
  );
}
