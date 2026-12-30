import { ChevronDown, Copy, Download, RefreshCw, ShieldCheck } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { copyToClipboard, type KoraClient } from "../api/client";
import {
  buildCodexTomlSnippet,
  buildMcpConfigSnippet,
  buildOpenCodeSnippet,
  connectAgentClient,
  disconnectAgentClient,
  discoverVoiceEngine,
  getDesktopInfo,
  getVoiceEngineStatus,
  isTauriRuntime,
  listAgentClients,
  pickFolder,
  registerKoraInUserPath,
  startVoiceEngine,
  stopVoiceEngine,
  syncAllConnectedSkills,
} from "../api/desktop";
import type {
  AgentClientInfo,
  DesktopInfo,
  DiscoveredModel,
  EmbeddingReindexReport,
  GraphRebuildReport,
  HealthResponse,
  IngestStatusResponse,
  VoiceEngineStatus,
} from "../api/types";
import {
  ACCENT_COLORS,
  ACCENT_PRESETS,
  friendlyError,
  useI18n,
  type ThemeMode,
} from "../i18n";

type VoiceMode = "local" | "external";
type ManualConfigFormat = "standard" | "codex" | "opencode";

const VOICE_MODE_KEY = "kora-voice-engine-mode";

interface SettingsViewProps {
  client: KoraClient;
  health: HealthResponse | null;
  desktopInfo?: DesktopInfo | null;
  theme: ThemeMode;
  onThemeChange: (theme: ThemeMode) => void;
  onReopenOnboarding: () => void;
  onChanged: () => void;
  onAsrUpdated?: () => void;
}

export function SettingsView({
  client,
  health,
  desktopInfo,
  theme,
  onThemeChange,
  onReopenOnboarding,
  onChanged,
  onAsrUpdated,
}: SettingsViewProps) {
  const { locale, setLocale, accent, setAccent, t } = useI18n();
  const [desktop, setDesktop] = useState<DesktopInfo | null>(desktopInfo ?? null);
  const [voiceMode, setVoiceMode] = useState<VoiceMode>(() => readVoiceMode());
  const [models, setModels] = useState<DiscoveredModel[]>([]);
  const [modelPath, setModelPath] = useState("");
  const [repoPath, setRepoPath] = useState("");
  const [port, setPort] = useState(18000);
  const [engine, setEngine] = useState<VoiceEngineStatus | null>(null);
  const [logsOpen, setLogsOpen] = useState(false);
  const [manualOpen, setManualOpen] = useState(false);
  const [manualFormat, setManualFormat] = useState<ManualConfigFormat>("standard");
  const [syncingSkills, setSyncingSkills] = useState(false);
  const [externalUrl, setExternalUrl] = useState(
    health?.asr_server_url ?? "http://127.0.0.1:18000",
  );
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [rebuild, setRebuild] = useState<GraphRebuildReport | null>(null);
  const [rebuilding, setRebuilding] = useState(false);
  const [reindex, setReindex] = useState<EmbeddingReindexReport | null>(null);
  const [reindexing, setReindexing] = useState(false);
  const [agentClients, setAgentClients] = useState<AgentClientInfo[]>([]);
  const [agentBusyId, setAgentBusyId] = useState<string | null>(null);
  const [ingestStatus, setIngestStatus] = useState<IngestStatusResponse | null>(null);
  const [syncingL0, setSyncingL0] = useState(false);
  const [exportingVoice, setExportingVoice] = useState(false);
  const [copyingDiagnostics, setCopyingDiagnostics] = useState(false);
  const [diagnosticsCopied, setDiagnosticsCopied] = useState(false);
  const agentBusyRef = useRef(false);
  const desktopRuntime = isTauriRuntime();

  useEffect(() => {
    if (desktopInfo) setDesktop(desktopInfo);
  }, [desktopInfo]);

  useEffect(() => {
    let cancelled = false;
    listAgentClients()
      .then((clients) => {
        if (!cancelled) setAgentClients(clients);
      })
      .catch(() => {
        if (!cancelled) setAgentClients([]);
      });
    const ingestPromise =
      typeof client.getIngestStatus === "function"
        ? client.getIngestStatus().catch(() => null)
        : Promise.resolve(null);
    Promise.all([
      getDesktopInfo(),
      discoverVoiceEngine(),
      getVoiceEngineStatus(),
      client.getAsrConfig().catch(() => null),
      ingestPromise,
    ]).then(([info, discovery, status, asr, ingest]) => {
      if (cancelled) return;
      if (info) setDesktop(info);
      if (discovery) {
        setModels(discovery.models);
        setRepoPath(discovery.config.repo_path || discovery.default_repo_path);
        setPort(discovery.config.port || 18000);
        const recommended =
          discovery.models.find((model) => model.recommended) ?? discovery.models[0];
        setModelPath(discovery.config.model_path || recommended?.path || "");
      }
      if (status) setEngine(status);
      if (asr?.asr_server_url) setExternalUrl(asr.asr_server_url);
      if (ingest && typeof ingest.total_events === "number" && Array.isArray(ingest.sources)) {
        setIngestStatus(ingest);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [client]);

  useEffect(() => {
    if (voiceMode !== "local") return;
    let cancelled = false;
    const tick = async () => {
      const status = await getVoiceEngineStatus();
      if (!cancelled && status) setEngine(status);
    };
    const id = window.setInterval(() => {
      void tick();
    }, 2500);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [voiceMode, engine?.running]);

  const mcpSnippet = useMemo(() => {
    const snippetInfo = {
      kora_home: desktop?.kora_home || health?.kora_home || "D:\\kora_data",
      mcp_exe_path: desktop?.mcp_exe_path || "kora-mcp",
    };
    if (manualFormat === "codex") return buildCodexTomlSnippet(snippetInfo);
    if (manualFormat === "opencode") return buildOpenCodeSnippet(snippetInfo);
    return buildMcpConfigSnippet(snippetInfo);
  }, [desktop, health, manualFormat]);

  const sortedAgentClients = useMemo(() => {
    const rank = (status: AgentClientInfo["status"]) =>
      status === "connected" ? 0 : status === "available" ? 1 : 2;
    return [...agentClients].sort((a, b) => rank(a.status) - rank(b.status));
  }, [agentClients]);

  const hasOutdatedConnectedSkills = useMemo(
    () =>
      agentClients.some(
        (agent) =>
          agent.status === "connected" &&
          (agent.skill_status === "outdated" || agent.skill_status === "missing"),
      ),
    [agentClients],
  );

  function persistMode(next: VoiceMode) {
    setVoiceMode(next);
    try {
      localStorage.setItem(VOICE_MODE_KEY, next);
    } catch {
      // Persistence is best-effort.
    }
  }

  async function browseModel() {
    const picked = await pickFolder({ title: t("settings.modelFolder") });
    if (!picked) return;
    setModelPath(picked);
    setModels((current) => {
      if (current.some((model) => model.path === picked)) return current;
      return [
        ...current,
        {
          name: folderName(picked),
          display_name: folderName(picked),
          tier: "custom",
          path: picked,
          size_mb: 0,
          recommended: false,
        },
      ];
    });
  }

  async function browseRepo() {
    const picked = await pickFolder({ title: t("settings.repoPath") });
    if (picked) setRepoPath(picked);
  }

  async function startEngine() {
    if (busy || !modelPath.trim() || !repoPath.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const status = await startVoiceEngine({
        model_path: modelPath.trim(),
        repo_path: repoPath.trim(),
        port,
      });
      setEngine(status);
      onChanged();
      onAsrUpdated?.();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function stopEngine() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const status = await stopVoiceEngine();
      setEngine(status);
      onChanged();
      onAsrUpdated?.();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function saveAndTest() {
    const url = externalUrl.trim();
    if (!url || busy) return;
    setBusy(true);
    setError(null);
    try {
      const config = await client.updateAsrConfig(url);
      setExternalUrl(config.asr_server_url);
      const asr = await client.getAsrHealth();
      setNotice(asr.reachable ? t("settings.testOk") : t("settings.testFail"));
      onChanged();
      onAsrUpdated?.();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function connectClient(clientId: string) {
    if (busy || agentBusyRef.current) return;
    agentBusyRef.current = true;
    setAgentBusyId(clientId);
    setError(null);
    try {
      const result = await connectAgentClient(clientId);
      setAgentClients((current) =>
        current.map((item) => (item.id === result.client.id ? result.client : item)),
      );
      const hintKey = result.client.post_connect_hint;
      const hintMsg = hintKey ? t(`settings.postConnectHints.${hintKey}`) : "";
      setNotice(
        hintMsg && !hintMsg.startsWith("settings.postConnectHints.")
          ? `${t("settings.connectOk", { name: result.client.name })} ${hintMsg}`
          : t("settings.connectOk", { name: result.client.name }),
      );
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      agentBusyRef.current = false;
      setAgentBusyId(null);
    }
  }

  async function disconnectClient(clientId: string) {
    if (busy || agentBusyRef.current) return;
    agentBusyRef.current = true;
    setAgentBusyId(clientId);
    setError(null);
    try {
      const clientInfo = await disconnectAgentClient(clientId);
      setAgentClients((current) =>
        current.map((item) => (item.id === clientInfo.id ? clientInfo : item)),
      );
      setNotice(t("settings.disconnectOk", { name: clientInfo.name }));
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      agentBusyRef.current = false;
      setAgentBusyId(null);
    }
  }

  async function syncConnectedSkills() {
    if (busy || syncingSkills || agentBusyRef.current) return;
    setSyncingSkills(true);
    setError(null);
    try {
      const report = await syncAllConnectedSkills();
      const refreshed = await listAgentClients();
      setAgentClients(refreshed);
      setNotice(
        report.updated_clients.length > 0
          ? t("settings.agentSyncSkillsDone", { count: report.updated_clients.length })
          : t("settings.agentSyncSkillsCurrent"),
      );
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSyncingSkills(false);
    }
  }

  async function registerPath() {
    if (busy || agentBusyRef.current) return;
    setBusy(true);
    setError(null);
    try {
      const result = await registerKoraInUserPath();
      setNotice(result.already_present ? t("settings.pathAlready") : t("settings.pathAdded"));
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function copyConfig() {
    try {
      await copyToClipboard(mcpSnippet);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function copyDiagnosticsReport() {
    if (busy || copyingDiagnostics || typeof client.getDoctor !== "function") return;
    setCopyingDiagnostics(true);
    setError(null);
    setNotice(null);
    try {
      const report = await client.getDoctor();
      const text =
        typeof report.markdown === "string" && report.markdown.trim()
          ? report.markdown
          : JSON.stringify(report, null, 2);
      await copyToClipboard(text);
      setDiagnosticsCopied(true);
      window.setTimeout(() => setDiagnosticsCopied(false), 1800);
      const count = Array.isArray(report.findings) ? report.findings.length : 0;
      setNotice(
        count > 0
          ? t("settings.diagnosticsCopiedFindings", { count })
          : t("settings.diagnosticsCopiedOk"),
      );
    } catch {
      setError(t("settings.diagnosticsFailed"));
    } finally {
      setCopyingDiagnostics(false);
    }
  }

  async function rebuildGraph() {
    if (busy) return;
    setBusy(true);
    setRebuilding(true);
    setError(null);
    try {
      const report = await client.rebuildGraph();
      setRebuild(report);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
      setRebuilding(false);
    }
  }

  async function reindexEmbeddings() {
    if (busy) return;
    setBusy(true);
    setReindexing(true);
    setError(null);
    try {
      const report = await client.reindexEmbeddings();
      setReindex(report);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
      setReindexing(false);
    }
  }

  async function syncLocalSessions() {
    if (busy || syncingL0 || typeof client.syncLocalIngest !== "function") return;
    setSyncingL0(true);
    setError(null);
    try {
      const report = await client.syncLocalIngest();
      setNotice(
        report.inserted > 0
          ? t("memories.syncDone", {
              inserted: report.inserted,
              redacted: report.secrets_redacted,
            })
          : t("memories.syncNone"),
      );
      if (typeof client.getIngestStatus === "function") {
        const refreshed = await client.getIngestStatus().catch(() => null);
        if (refreshed) setIngestStatus(refreshed);
      }
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSyncingL0(false);
    }
  }

  async function exportVoiceCorrections() {
    if (busy || exportingVoice || typeof client.exportWhisperPairs !== "function") return;
    setExportingVoice(true);
    setError(null);
    try {
      const result = await client.exportWhisperPairs(500);
      if (!result.pairs || result.pairs.length === 0) {
        setNotice(t("settings.captureNoPairs"));
        return;
      }
      const jsonl = `${result.pairs.map((row) => JSON.stringify(row)).join("\n")}\n`;
      const blob = new Blob([jsonl], { type: "application/x-ndjson;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = "kora-whisper-corrections.jsonl";
      anchor.click();
      URL.revokeObjectURL(url);
      setNotice(t("settings.captureExported", { count: result.count }));
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setExportingVoice(false);
    }
  }

  const running = engine?.running === true;
  const shared = engine?.shared_instance === true;
  const managed = engine?.managed_by_self === true;
  const logTail = (engine?.logs ?? []).slice(-24);
  const neuralEmbedder = isNeuralEmbedder(health?.embedder_model);

  return (
    <div className="h-full overflow-y-auto bg-canvas px-8 py-7">
      <div className="mx-auto flex max-w-[700px] flex-col gap-6">
        <header>
          <h1 className="text-[23px] font-semibold tracking-[-0.03em]">{t("settings.title")}</h1>
        </header>

        {error && (
          <p role="alert" className="rounded-xl bg-amber/10 px-3.5 py-2.5 text-[13px] text-amber">
            {error}
          </p>
        )}
        {notice && (
          <p role="status" className="rounded-xl bg-emerald/10 px-3.5 py-2.5 text-[13px] text-emerald">
            {notice}
          </p>
        )}

        <SettingsGroup title={t("settings.groups.appearance")}>
          <SettingsRow label={t("settings.language")}>
            <div className="seg-control">
              <button
                type="button"
                aria-pressed={locale === "zh-CN"}
                onClick={() => setLocale("zh-CN")}
                className="seg-item"
              >
                {t("settings.chinese")}
              </button>
              <button
                type="button"
                aria-pressed={locale === "en"}
                onClick={() => setLocale("en")}
                className="seg-item"
              >
                {t("settings.english")}
              </button>
            </div>
          </SettingsRow>
          <SettingsRow label={t("settings.theme")}>
            <div className="seg-control">
              <button
                type="button"
                aria-pressed={theme === "light"}
                onClick={() => onThemeChange("light")}
                className="seg-item"
              >
                {t("settings.light")}
              </button>
              <button
                type="button"
                aria-pressed={theme === "dark"}
                onClick={() => onThemeChange("dark")}
                className="seg-item"
              >
                {t("settings.dark")}
              </button>
            </div>
          </SettingsRow>
          <SettingsRow label={t("settings.accent")}>
            <div className="flex items-center gap-2.5">
              {ACCENT_PRESETS.map((preset) => (
                <button
                  key={preset}
                  type="button"
                  className="accent-swatch"
                  style={{ background: ACCENT_COLORS[preset][theme] }}
                  aria-label={t(`accent.${preset}`)}
                  aria-pressed={accent === preset}
                  onClick={() => setAccent(preset)}
                />
              ))}
            </div>
          </SettingsRow>
          <SettingsRow label={t("sidebar.guide")}>
            <button type="button" className="btn-quiet" onClick={onReopenOnboarding}>
              {t("settings.reopenGuide")}
            </button>
          </SettingsRow>
        </SettingsGroup>

        <SettingsGroup title={t("settings.groups.agents")} hint={t("settings.agentsHint")}>
          <div className="p-4">
            {!desktopRuntime && (
              <p className="mb-3 text-[12.5px] text-muted">{t("settings.desktopOnly")}</p>
            )}
            {sortedAgentClients.length > 0 && (
              <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
                {sortedAgentClients.map((agent) => (
                  <li
                    key={agent.id}
                    className="flex flex-wrap items-center gap-2.5 px-3.5 py-2.5"
                  >
                    <span className="text-[13.5px] font-medium">{agent.name}</span>
                    <span className={`pill ${agentStatusClass(agent.status)}`}>
                      {agentStatusLabel(agent.status, t)}
                    </span>
                    {agent.status === "connected" &&
                      (agent.skill_status === "outdated" || agent.skill_status === "missing") && (
                        <span className="pill text-amber">{t("settings.agentSkillOutdated")}</span>
                      )}
                    {agent.has_space_warning && (
                      <span className="pill text-amber">{t("settings.agentSpaceWarning")}</span>
                    )}
                    <span className="ml-auto flex items-center gap-1.5">
                      {agent.status === "connected" ? (
                        <>
                          <button
                            type="button"
                            className="btn-quiet py-1 text-[12px]"
                            disabled={busy || Boolean(agentBusyId)}
                            onClick={() => void connectClient(agent.id)}
                          >
                            {t("settings.agentResync")}
                          </button>
                          <button
                            type="button"
                            className="btn-quiet py-1 text-[12px]"
                            disabled={busy || Boolean(agentBusyId)}
                            onClick={() => void disconnectClient(agent.id)}
                          >
                            {t("settings.agentDisconnect")}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="btn-primary py-1 text-[12px]"
                          disabled={busy || Boolean(agentBusyId)}
                          onClick={() => void connectClient(agent.id)}
                        >
                          {t("settings.agentConnect")}
                        </button>
                      )}
                    </span>
                  </li>
                ))}
              </ul>
            )}

            <div className="mt-3 flex flex-wrap items-center gap-2">
              {desktopRuntime && hasOutdatedConnectedSkills && (
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy || syncingSkills || Boolean(agentBusyId)}
                  onClick={() => void syncConnectedSkills()}
                >
                  <RefreshCw
                    size={12.5}
                    strokeWidth={1.7}
                    className={syncingSkills ? "animate-spin" : ""}
                    aria-hidden
                  />
                  {t("settings.agentSyncSkills")}
                </button>
              )}
              {desktopRuntime && (
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy || Boolean(agentBusyId)}
                  onClick={() => void registerPath()}
                >
                  {t("settings.registerPath")}
                </button>
              )}
              <button
                type="button"
                aria-expanded={manualOpen}
                onClick={() => setManualOpen((open) => !open)}
                className="inline-flex items-center gap-1 text-[12px] text-muted hover:text-ink"
              >
                <ChevronDown
                  size={13}
                  strokeWidth={1.7}
                  className={`transition-transform ${manualOpen ? "" : "-rotate-90"}`}
                  aria-hidden
                />
                {t("settings.manualConfig")}
              </button>
            </div>

            {manualOpen && (
              <div className="mt-3 flex flex-col gap-2.5">
                <div className="seg-control self-start">
                  {(["standard", "codex", "opencode"] as const).map((fmt) => (
                    <button
                      key={fmt}
                      type="button"
                      aria-pressed={manualFormat === fmt}
                      onClick={() => setManualFormat(fmt)}
                      className="seg-item"
                    >
                      {t(`settings.manualFormats.${fmt}`)}
                    </button>
                  ))}
                </div>
                <pre
                  data-testid="manual-mcp-snippet"
                  className="max-h-[250px] overflow-auto rounded-xl border border-line bg-surface px-3.5 py-3 text-[11.5px] leading-5"
                >
                  {mcpSnippet}
                </pre>
                <button type="button" className="btn-quiet self-start" onClick={() => void copyConfig()}>
                  <Copy size={12.5} strokeWidth={1.65} aria-hidden />
                  {copied ? t("common.copied") : t("settings.copyConfig")}
                </button>
              </div>
            )}
          </div>
        </SettingsGroup>

        <SettingsGroup title={t("settings.groups.voice")} hint={t("settings.voiceHint")}>
          <div className="flex flex-col gap-3.5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="seg-control">
                <button
                  type="button"
                  aria-pressed={voiceMode === "local"}
                  onClick={() => persistMode("local")}
                  className="seg-item"
                >
                  {t("settings.modeLocal")}
                </button>
                <button
                  type="button"
                  aria-pressed={voiceMode === "external"}
                  onClick={() => persistMode("external")}
                  className="seg-item"
                >
                  {t("settings.modeExternal")}
                </button>
              </div>
              <span className={`pill ${running ? "text-emerald" : "text-muted"}`}>
                <span
                  className={`h-1.5 w-1.5 rounded-full ${running ? "bg-emerald" : "bg-subtle/50"}`}
                  aria-hidden
                />
                {shared
                  ? t("settings.statusShared")
                  : running
                    ? t("settings.statusRunning")
                    : t("settings.statusStopped")}
              </span>
            </div>

            {voiceMode === "local" ? (
              <>
                <label className="text-[12px] text-muted">
                  {t("settings.models")}
                  <div className="mt-1 flex gap-2">
                    <select
                      aria-label={t("settings.models")}
                      className="field"
                      value={modelPath}
                      onChange={(event) => setModelPath(event.target.value)}
                    >
                      {models.length === 0 && <option value="">{t("settings.noModels")}</option>}
                      {models.map((model) => (
                        <option key={model.path} value={model.path}>
                          {formatModelOption(model, t("common.recommended"))}
                        </option>
                      ))}
                    </select>
                    <button type="button" className="btn-quiet shrink-0" onClick={() => void browseModel()}>
                      {t("common.browse")}
                    </button>
                  </div>
                </label>

                <div className="grid gap-3 sm:grid-cols-[1fr_110px]">
                  <label className="text-[12px] text-muted">
                    {t("settings.repoPath")}
                    <div className="mt-1 flex gap-2">
                      <input
                        aria-label={t("settings.repoPath")}
                        className="field"
                        value={repoPath}
                        onChange={(event) => setRepoPath(event.target.value)}
                      />
                      <button type="button" className="btn-quiet shrink-0" onClick={() => void browseRepo()}>
                        {t("settings.browseRepo")}
                      </button>
                    </div>
                  </label>
                  <label className="text-[12px] text-muted">
                    {t("settings.port")}
                    <input
                      aria-label={t("settings.port")}
                      type="number"
                      min={1}
                      max={65535}
                      className="field mt-1"
                      value={port}
                      onChange={(event) => setPort(Number(event.target.value) || 18000)}
                    />
                  </label>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={busy || running || !modelPath.trim() || !repoPath.trim()}
                    onClick={() => void startEngine()}
                  >
                    {t("settings.startEngine")}
                  </button>
                  {managed && (
                    <button
                      type="button"
                      className="btn-quiet"
                      disabled={busy}
                      onClick={() => void stopEngine()}
                    >
                      {t("settings.stopEngine")}
                    </button>
                  )}
                  <button
                    type="button"
                    aria-expanded={logsOpen}
                    onClick={() => setLogsOpen((open) => !open)}
                    className="ml-auto text-[12px] text-muted hover:text-ink"
                  >
                    {t("settings.engineLogs")}
                  </button>
                </div>

                {engine?.last_error && <p className="text-[12px] text-amber">{engine.last_error}</p>}
                {logsOpen && (
                  <pre className="max-h-[160px] overflow-auto rounded-xl border border-line bg-surface px-3 py-2.5 text-[11px] leading-5">
                    {logTail.length > 0 ? logTail.join("\n") : "—"}
                  </pre>
                )}
              </>
            ) : (
              <div className="flex gap-2">
                <input
                  aria-label={t("settings.externalUrl")}
                  className="field"
                  value={externalUrl}
                  onChange={(event) => setExternalUrl(event.target.value)}
                  placeholder="http://127.0.0.1:18000"
                />
                <button
                  type="button"
                  className="btn-primary shrink-0"
                  disabled={busy || !externalUrl.trim()}
                  onClick={() => void saveAndTest()}
                >
                  {t("settings.saveTest")}
                </button>
              </div>
            )}
          </div>
        </SettingsGroup>

        <SettingsGroup title={t("settings.groups.library")}>
          <div className="flex flex-col gap-4 p-4">
            <dl className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
              <Stat label={t("settings.notes")} value={health?.note_count ?? "—"} />
              <Stat label={t("settings.memories")} value={health?.active_memory_count ?? "—"} />
              <Stat label={t("settings.entities")} value={health?.entity_count ?? "—"} />
              <Stat label={t("settings.edges")} value={health?.edge_count ?? "—"} />
            </dl>
            <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]">
              <span className="text-muted">{t("settings.embedder")}</span>
              <span
                data-testid="embedder-badge"
                className={`pill ${neuralEmbedder ? "text-emerald" : "text-muted"}`}
              >
                {neuralEmbedder
                  ? `${health?.embedder_model} · ${t("settings.offlineNeural")}`
                  : (health?.embedder_model ?? "—")}
              </span>
            </div>
            <div className="flex flex-col gap-1 border-t border-line/70 pt-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]">
                <span className="text-muted">{t("settings.gateEngine")}</span>
                <span
                  data-testid="gate-badge"
                  className={`pill ${
                    health?.gate_model || ingestStatus?.gate_active ? "text-emerald" : "text-muted"
                  }`}
                >
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      health?.gate_model || ingestStatus?.gate_active
                        ? "bg-emerald"
                        : "bg-subtle/50"
                    }`}
                    aria-hidden
                  />
                  {health?.gate_model || ingestStatus?.gate_active
                    ? t("settings.gateReady")
                    : t("settings.gateFallback")}
                </span>
              </div>
              <p className="text-[11.5px] text-subtle">{t("settings.gateHint")}</p>
            </div>
            <div className="flex flex-wrap gap-2">
              <button type="button" className="btn-quiet" disabled={busy} onClick={() => void rebuildGraph()}>
                {rebuilding ? t("settings.rebuilding") : t("settings.rebuild")}
              </button>
              <button
                type="button"
                className="btn-quiet"
                disabled={busy}
                onClick={() => void reindexEmbeddings()}
              >
                {reindexing ? t("settings.reindexing") : t("settings.reindex")}
              </button>
            </div>
            {rebuild && (
              <p role="status" className="text-[12px] text-muted">
                {t("settings.rebuilt", {
                  notes: rebuild.notes_indexed,
                  entities: rebuild.entity_count,
                })}
              </p>
            )}
            {reindex && (
              <p role="status" data-testid="reindex-report" className="text-[12px] text-muted">
                {t("settings.reindexed", {
                  chunks: reindex.chunks_reindexed,
                  memories: reindex.memories_reindexed,
                })}
              </p>
            )}
          </div>
        </SettingsGroup>

        {ingestStatus && (
          <SettingsGroup
            title={t("settings.groups.capture")}
            hint={t("settings.captureHint")}
          >
            <div className="flex flex-col gap-3.5 p-4">
              <div className="grid gap-2.5 sm:grid-cols-3">
                {ingestStatus.sources.map((src) => (
                  <div
                    key={src.source}
                    className="flex flex-col gap-1 rounded-xl bg-surface px-3 py-2.5"
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="text-[13px] font-medium">
                        {formatCaptureSourceName(src.source)}
                      </span>
                      <span
                        className={`h-1.5 w-1.5 rounded-full ${
                          src.detected ? "bg-emerald" : "bg-subtle/40"
                        }`}
                        title={
                          src.detected
                            ? t("settings.captureDetected")
                            : t("settings.captureNotFound")
                        }
                        aria-hidden
                      />
                    </div>
                    <span className="text-[11.5px] text-subtle tabular-nums">
                      {src.event_count > 0
                        ? t("settings.captureCounts", {
                            total: src.event_count,
                            pending: src.pending_count,
                          })
                        : src.detected
                          ? t("settings.captureDetected")
                          : t("settings.captureNotFound")}
                    </span>
                  </div>
                ))}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy || syncingL0}
                  onClick={() => void syncLocalSessions()}
                >
                  <RefreshCw
                    size={13}
                    strokeWidth={1.7}
                    className={syncingL0 ? "animate-spin" : ""}
                    aria-hidden
                  />
                  {syncingL0 ? t("memories.syncingSessions") : t("settings.captureSyncNow")}
                </button>
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy || exportingVoice}
                  onClick={() => void exportVoiceCorrections()}
                >
                  <Download size={13} strokeWidth={1.7} aria-hidden />
                  {t("settings.captureExportVoice")}
                </button>
                {ingestStatus.secrets_redacted_total > 0 && (
                  <span className="ml-auto inline-flex items-center gap-1.5 text-[11.5px] text-subtle">
                    <ShieldCheck size={13} strokeWidth={1.7} className="text-emerald" aria-hidden />
                    {t("settings.captureRedacted", { count: ingestStatus.secrets_redacted_total })}
                  </span>
                )}
              </div>
            </div>
          </SettingsGroup>
        )}

        <SettingsGroup title={t("settings.groups.about")}>
          <SettingsRow label={t("settings.koraHome")}>
            <span
              className="max-w-[340px] truncate text-[12.5px] text-muted"
              title={desktop?.kora_home || health?.kora_home}
            >
              {desktop?.kora_home || health?.kora_home || "—"}
            </span>
          </SettingsRow>
          <SettingsRow label={t("settings.version")}>
            <span className="text-[12.5px] text-muted">
              v{desktop?.version || health?.version || "4.2.0"}
            </span>
          </SettingsRow>
          <SettingsRow label={t("settings.diagnostics")}>
            <button
              type="button"
              data-testid="copy-diagnostics-btn"
              className="btn-quiet"
              disabled={busy || copyingDiagnostics}
              onClick={() => void copyDiagnosticsReport()}
            >
              <Copy size={12.5} strokeWidth={1.65} aria-hidden />
              {copyingDiagnostics
                ? t("settings.copyingDiagnostics")
                : diagnosticsCopied
                  ? t("common.copied")
                  : t("settings.copyDiagnostics")}
            </button>
          </SettingsRow>
        </SettingsGroup>
      </div>
    </div>
  );
}

function SettingsGroup({
  title,
  hint,
  children,
}: {
  title: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <section>
      <div className="mb-2 px-1">
        <h2 className="text-[12.5px] font-semibold tracking-[-0.01em] text-muted">{title}</h2>
        {hint && <p className="mt-0.5 text-[12px] text-subtle">{hint}</p>}
      </div>
      <div className="settings-group divide-y divide-line">{children}</div>
    </section>
  );
}

function SettingsRow({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
      <span className="text-[13.5px] font-medium">{label}</span>
      <div>{children}</div>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: string | number }) {
  return (
    <div className="rounded-xl bg-surface px-3 py-2.5">
      <dt className="text-[11px] text-subtle">{label}</dt>
      <dd className="mt-0.5 text-[15px] font-semibold tabular-nums">{value}</dd>
    </div>
  );
}

function formatModelOption(model: DiscoveredModel, recommended: string): string {
  const title = model.display_name || model.name;
  const mark = model.recommended ? ` · ${recommended}` : "";
  const size = model.size_mb > 0 ? ` · ${model.size_mb} MB` : "";
  return `${title}${mark}${size}`;
}

function folderName(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function readVoiceMode(): VoiceMode {
  try {
    return localStorage.getItem(VOICE_MODE_KEY) === "external" ? "external" : "local";
  } catch {
    return "local";
  }
}

function isNeuralEmbedder(model: string | undefined): boolean {
  if (!model) return false;
  const needle = model.toLowerCase();
  return needle.includes("onnx") || needle.includes("bge");
}

function agentStatusClass(status: AgentClientInfo["status"]): string {
  if (status === "connected") return "text-emerald";
  if (status === "available") return "text-accent";
  return "text-muted";
}

function formatCaptureSourceName(source: string): string {
  const norm = source.trim().toLowerCase();
  if (norm === "antigravity") return "Antigravity";
  if (norm === "cursor") return "Cursor";
  if (norm === "whisperflow") return "WhisperFlow";
  if (norm === "codex") return "Codex";
  if (norm === "claude_code") return "Claude Code";
  if (norm === "workbuddy") return "WorkBuddy";
  return source;
}

function agentStatusLabel(status: AgentClientInfo["status"], t: (key: string) => string): string {
  if (status === "connected") return t("settings.agentConnected");
  if (status === "available") return t("settings.agentDetected");
  return t("settings.agentNotFound");
}
