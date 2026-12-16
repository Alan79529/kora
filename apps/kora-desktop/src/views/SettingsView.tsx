import { useEffect, useMemo, useRef, useState } from "react";
import { copyToClipboard, errorMessage, type KoraClient } from "../api/client";
import {
  buildCursorMcpSnippet,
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
} from "../api/desktop";
import type {
  AgentClientInfo,
  DesktopInfo,
  DiscoveredModel,
  EmbeddingReindexReport,
  GraphRebuildReport,
  HealthResponse,
  VoiceEngineStatus,
} from "../api/types";
import {
  ACCENT_COLORS,
  ACCENT_PRESETS,
  useI18n,
  type AccentPreset,
  type ThemeMode,
} from "../i18n";

type VoiceMode = "local" | "external";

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
  const [externalUrl, setExternalUrl] = useState(health?.asr_server_url ?? "http://127.0.0.1:8000");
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
    Promise.all([getDesktopInfo(), discoverVoiceEngine(), getVoiceEngineStatus(), client.getAsrConfig().catch(() => null)]).then(
      ([info, discovery, status, asr]) => {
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
      },
    );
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
    }, 1500);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [voiceMode, engine?.running]);

  const mcpSnippet = useMemo(
    () =>
      buildCursorMcpSnippet({
        kora_home: desktop?.kora_home || health?.kora_home || "D:\\kora_data",
        mcp_exe_path: desktop?.mcp_exe_path || "kora-mcp.exe",
      }),
    [desktop, health],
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
        { name: folderName(picked), path: picked, size_mb: 0, recommended: false },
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
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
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
      setNotice(
        asr.reachable
          ? t("settings.testOk", { url: asr.asr_server_url })
          : t("settings.testFail", { url: asr.asr_server_url }),
      );
      onChanged();
      onAsrUpdated?.();
    } catch (caught) {
      setError(errorMessage(caught));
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
      setNotice(
        result.backup_path
          ? t("settings.connectOkBackup", { name: result.client.name })
          : t("settings.connectOk", { name: result.client.name }),
      );
    } catch (caught) {
      setError(errorMessage(caught));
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
      setAgentClients((current) => current.map((item) => (item.id === clientInfo.id ? clientInfo : item)));
      setNotice(t("settings.disconnectOk", { name: clientInfo.name }));
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      agentBusyRef.current = false;
      setAgentBusyId(null);
    }
  }

  async function registerPath() {
    if (busy || agentBusyRef.current) return;
    setBusy(true);
    setError(null);
    try {
      const result = await registerKoraInUserPath();
      if (result.already_present) {
        setNotice(t("settings.pathAlready", { directory: result.directory }));
      } else if (result.added) {
        setNotice(t("settings.pathAdded", { directory: result.directory }));
      } else {
        setNotice(result.message);
      }
    } catch (caught) {
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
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
      setNotice(null);
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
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
      setNotice(null);
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
      setReindexing(false);
    }
  }

  const embedderModel = health?.embedder_model ?? "—";
  const neuralEmbedder = isNeuralEmbedder(health?.embedder_model);

  const running = engine?.running === true;
  const logTail = (engine?.logs ?? []).slice(-24);
  const selected = models.find((model) => model.path === modelPath);

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto flex max-w-3xl flex-col gap-5">
        <header>
          <h1 className="text-[26px] font-semibold tracking-[-0.03em]">{t("settings.title")}</h1>
          <p className="mt-1 text-[13px] text-muted">{t("settings.subtitle")}</p>
        </header>
        {error && (
          <p role="alert" className="text-[13px] text-amber">
            {error}
          </p>
        )}
        {notice && (
          <p role="status" className="text-[13px] text-emerald">
            {notice}
          </p>
        )}

        <section className="card p-5">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("settings.appearanceTitle")}</h2>
          <p className="mt-1 text-[13px] text-muted">{t("settings.appearanceHint")}</p>
          <div className="mt-4 flex flex-col gap-4">
            <fieldset>
              <legend className="text-[12px] font-medium text-muted">{t("onboarding.language")}</legend>
              <div className="mt-2 flex gap-1.5">
                <Segment pressed={locale === "zh-CN"} onClick={() => setLocale("zh-CN")}>
                  {t("settings.chinese")}
                </Segment>
                <Segment pressed={locale === "en"} onClick={() => setLocale("en")}>
                  {t("settings.english")}
                </Segment>
              </div>
            </fieldset>
            <fieldset>
              <legend className="text-[12px] font-medium text-muted">{t("onboarding.theme")}</legend>
              <div className="mt-2 flex gap-1.5">
                <Segment pressed={theme === "light"} onClick={() => onThemeChange("light")}>
                  {t("onboarding.light")}
                </Segment>
                <Segment pressed={theme === "dark"} onClick={() => onThemeChange("dark")}>
                  {t("onboarding.dark")}
                </Segment>
              </div>
            </fieldset>
            <fieldset>
              <legend className="text-[12px] font-medium text-muted">{t("onboarding.accents")}</legend>
              <div className="mt-2 flex gap-2.5">
                {ACCENT_PRESETS.map((preset) => (
                  <AccentSwatch
                    key={preset}
                    preset={preset}
                    theme={theme}
                    selected={accent === preset}
                    label={t(`accent.${preset}`)}
                    onSelect={setAccent}
                  />
                ))}
              </div>
            </fieldset>
            <button type="button" className="btn-quiet self-start" onClick={onReopenOnboarding}>
              {t("settings.reopenGuide")}
            </button>
          </div>
        </section>

        <section className="card p-5">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("settings.voiceTitle")}</h2>
          <p className="mt-1 text-[13px] text-muted">{t("settings.voiceHint")}</p>
          <div className="mt-4 flex gap-1.5">
            <Segment pressed={voiceMode === "local"} onClick={() => persistMode("local")}>
              {t("settings.modeLocal")}
            </Segment>
            <Segment pressed={voiceMode === "external"} onClick={() => persistMode("external")}>
              {t("settings.modeExternal")}
            </Segment>
          </div>

          {voiceMode === "local" ? (
            <div className="mt-4 flex flex-col gap-3">
              <label className="text-[12px] text-muted">
                {t("settings.models")}
                <select
                  aria-label={t("settings.models")}
                  className="field mt-1"
                  value={modelPath}
                  onChange={(event) => setModelPath(event.target.value)}
                >
                  {models.length === 0 && <option value="">{t("settings.noModels")}</option>}
                  {models.map((model) => (
                    <option key={model.path} value={model.path}>
                      {modelLabel(model, t("common.recommended"), t("settings.sizeMb", { size: model.size_mb }))}
                    </option>
                  ))}
                </select>
              </label>
              {selected?.recommended && (
                <span className="pill self-start text-accent">
                  exp07_dpo_grpo · {t("settings.sizeMb", { size: selected.size_mb })}
                </span>
              )}
              <div className="flex flex-wrap gap-2">
                <button type="button" className="btn-quiet" onClick={() => void browseModel()}>
                  {t("settings.modelFolder")}
                </button>
              </div>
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
                  className="field mt-1 max-w-[140px]"
                  value={port}
                  onChange={(event) => setPort(Number(event.target.value) || 18000)}
                />
              </label>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  className="btn-primary"
                  disabled={busy || running || !modelPath.trim() || !repoPath.trim()}
                  onClick={() => void startEngine()}
                >
                  {t("settings.startEngine")}
                </button>
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy || !running}
                  onClick={() => void stopEngine()}
                >
                  {t("settings.stopEngine")}
                </button>
                <span className={`pill ${running ? "text-emerald" : "text-muted"}`}>
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${running ? "bg-emerald" : "bg-slate-400"}`}
                    aria-hidden
                  />
                  {running ? t("settings.statusRunning") : t("settings.statusStopped")}
                  {engine?.pid ? ` · pid ${engine.pid}` : ""}
                </span>
              </div>
              {engine?.last_error && <p className="text-[12px] text-amber">{engine.last_error}</p>}
              <div>
                <button
                  type="button"
                  className="text-[12px] font-medium text-muted"
                  aria-expanded={logsOpen}
                  onClick={() => setLogsOpen((open) => !open)}
                >
                  {t("settings.engineLogs")}
                </button>
                {logsOpen && (
                  <pre className="mt-2 max-h-[180px] overflow-auto rounded-xl bg-canvas px-3 py-3 text-[11px] leading-5">
                    {logTail.length > 0 ? logTail.join("\n") : "—"}
                  </pre>
                )}
              </div>
            </div>
          ) : (
            <div className="mt-4 flex flex-col gap-3">
              <label className="text-[12px] text-muted">
                {t("settings.externalUrl")}
                <input
                  aria-label={t("settings.externalUrl")}
                  className="field mt-1"
                  value={externalUrl}
                  onChange={(event) => setExternalUrl(event.target.value)}
                  placeholder="http://127.0.0.1:8000"
                />
              </label>
              <button
                type="button"
                className="btn-primary self-start"
                disabled={busy || !externalUrl.trim()}
                onClick={() => void saveAndTest()}
              >
                {t("settings.saveTest")}
              </button>
            </div>
          )}
        </section>

        <section className="card p-5">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("settings.mcpTitle")}</h2>
          <p className="mt-1 text-[13px] text-muted">{t("settings.mcpHint")}</p>
          <dl className="mt-3 grid gap-2 text-[13px]">
            <div className="flex justify-between gap-4">
              <dt className="text-muted">{t("settings.koraHome")}</dt>
              <dd className="truncate font-medium" title={desktop?.kora_home || health?.kora_home}>
                {desktop?.kora_home || health?.kora_home || "—"}
              </dd>
            </div>
            <div className="flex justify-between gap-4">
              <dt className="text-muted">{t("settings.mcpExe")}</dt>
              <dd className="truncate font-medium" title={desktop?.mcp_exe_path}>
                {desktop?.mcp_exe_path || "kora-mcp.exe"}
              </dd>
            </div>
          </dl>
          <button
            type="button"
            className="btn-primary mt-4"
            disabled={busy || Boolean(agentBusyId) || !desktopRuntime}
            onClick={() => void registerPath()}
          >
            {t("settings.registerPath")}
          </button>
          {!desktopRuntime && (
            <p className="mt-3 text-[12px] leading-5 text-muted">{t("settings.mcpDesktopOnly")}</p>
          )}
          {agentClients.length > 0 && (
            <ul className="mt-4 flex flex-col gap-2">
              {agentClients.map((agent) => (
                <li key={agent.id}>
                  <article
                    aria-label={agent.name}
                    className="flex flex-wrap items-center gap-2 rounded-xl border border-line bg-canvas px-3 py-2.5"
                  >
                    <span className="text-[13px] font-medium">{agent.name}</span>
                    <span className={`pill ${agentStatusClass(agent.status)}`}>{agentStatusLabel(agent.status, t)}</span>
                    {agent.has_space_warning && (
                      <span className="pill text-amber">{t("settings.agentSpaceWarning")}</span>
                    )}
                    <span className="ml-auto">
                      {agent.status === "connected" ? (
                        <button
                          type="button"
                          className="btn-quiet"
                          disabled={busy || Boolean(agentBusyId)}
                          onClick={() => void disconnectClient(agent.id)}
                        >
                          {t("settings.agentDisconnect")}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="btn-quiet"
                          disabled={busy || Boolean(agentBusyId)}
                          onClick={() => void connectClient(agent.id)}
                        >
                          {t("settings.agentConnect")}
                        </button>
                      )}
                    </span>
                  </article>
                </li>
              ))}
            </ul>
          )}
          <pre className="mt-3 max-h-[180px] overflow-auto rounded-xl bg-canvas px-3 py-3 text-[12px] leading-5">
            {mcpSnippet}
          </pre>
          <button type="button" className="btn-quiet mt-3" onClick={() => void copyConfig()}>
            {copied ? t("common.copied") : t("settings.copyMcpJson")}
          </button>
        </section>

        <section className="card p-5">
          <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("settings.vaultTitle")}</h2>
          <p className="mt-1 text-[13px] text-muted">{t("settings.vaultHint")}</p>
          <dl className="mt-4 grid grid-cols-2 gap-3 text-[13px] sm:grid-cols-4">
            <Stat label={t("settings.notes")} value={health?.note_count ?? "—"} />
            <Stat label={t("settings.memories")} value={health?.active_memory_count ?? "—"} />
            <Stat label={t("settings.entities")} value={health?.entity_count ?? "—"} />
            <Stat label={t("settings.edges")} value={health?.edge_count ?? "—"} />
          </dl>
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <span className="text-[12px] text-muted">{t("settings.embedder")}</span>
            <span
              data-testid="embedder-badge"
              className={`pill ${neuralEmbedder ? "text-emerald" : "text-muted"}`}
            >
              {neuralEmbedder ? (
                <>
                  <span className="h-1.5 w-1.5 rounded-full bg-emerald" aria-hidden />
                  {embedderModel} · {t("settings.offlineNeural")}
                </>
              ) : (
                embedderModel
              )}
            </span>
          </div>
          <div className="mt-4 flex flex-wrap gap-2">
            <button
              type="button"
              className="btn-primary"
              disabled={busy}
              onClick={() => void rebuildGraph()}
            >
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
            <p role="status" className="mt-2 text-[12px] text-muted">
              {t("settings.rebuilt", {
                notes: rebuild.notes_indexed,
                memories: rebuild.memories_indexed,
                entities: rebuild.entity_count,
                edges: rebuild.edge_count,
              })}
            </p>
          )}
          {reindex && (
            <p role="status" data-testid="reindex-report" className="mt-2 text-[12px] text-muted">
              {t("settings.reindexed", {
                chunks: reindex.chunks_reindexed,
                memories: reindex.memories_reindexed,
                dim: reindex.dim,
              })}
            </p>
          )}
        </section>
      </div>
    </div>
  );
}

function AccentSwatch({
  preset,
  theme,
  selected,
  label,
  onSelect,
}: {
  preset: AccentPreset;
  theme: ThemeMode;
  selected: boolean;
  label: string;
  onSelect: (accent: AccentPreset) => void;
}) {
  return (
    <button
      type="button"
      className="accent-swatch"
      style={{ background: ACCENT_COLORS[preset][theme] }}
      aria-label={label}
      aria-pressed={selected}
      onClick={() => onSelect(preset)}
    />
  );
}

function Segment({
  pressed,
  onClick,
  children,
}: {
  pressed: boolean;
  onClick: () => void;
  children: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={pressed}
      onClick={onClick}
      className={`rounded-lg px-3 py-1.5 text-[12.5px] font-semibold ${
        pressed ? "bg-accent text-white" : "bg-canvas text-muted"
      }`}
    >
      {children}
    </button>
  );
}

function Stat({ label, value }: { label: string; value: string | number }) {
  return (
    <div className="rounded-xl bg-canvas px-3 py-2">
      <dt className="text-[11px] uppercase tracking-[0.04em] text-muted">{label}</dt>
      <dd className="mt-0.5 font-semibold tabular-nums">{value}</dd>
    </div>
  );
}

function modelLabel(model: DiscoveredModel, recommended: string, size: string): string {
  const mark = model.recommended || model.name.includes("exp07_dpo_grpo") ? ` · ${recommended}` : "";
  return `${model.name}${mark} · ${size}`;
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
  if (status === "available") return "";
  return "text-muted";
}

function agentStatusLabel(
  status: AgentClientInfo["status"],
  t: (key: string) => string,
): string {
  if (status === "connected") return t("settings.agentConnected");
  if (status === "available") return t("settings.agentDetected");
  return t("settings.agentNotFound");
}
