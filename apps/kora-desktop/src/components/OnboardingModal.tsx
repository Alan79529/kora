import { Brain, Check, FileText, FolderInput, Mic, Plug, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { copyToClipboard, type KoraClient } from "../api/client";
import {
  buildMcpConfigSnippet,
  connectAgentClient,
  discoverVoiceEngine,
  getDesktopInfo,
  listAgentClients,
  pickFolder,
  startVoiceEngine,
} from "../api/desktop";
import type { AgentClientInfo, DesktopInfo, FolderImportReport } from "../api/types";
import { friendlyError, markOnboardingDone, useI18n } from "../i18n";

interface OnboardingModalProps {
  client: KoraClient;
  desktopInfo?: DesktopInfo | null;
  onChanged: () => void;
  onClose: () => void;
}

type GuideTab = "overview" | "import" | "connect" | "voice";

const TABS: GuideTab[] = ["overview", "import", "connect", "voice"];

export function OnboardingModal({
  client,
  desktopInfo,
  onChanged,
  onClose,
}: OnboardingModalProps) {
  const { t } = useI18n();
  const [tab, setTab] = useState<GuideTab>("overview");
  const [desktop, setDesktop] = useState<DesktopInfo | null>(desktopInfo ?? null);
  const [folderPath, setFolderPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [importReport, setImportReport] = useState<FolderImportReport | null>(null);
  const [agents, setAgents] = useState<AgentClientInfo[]>([]);
  const [connectingId, setConnectingId] = useState<string | null>(null);
  const connectingRef = useRef(false);

  useEffect(() => {
    if (desktopInfo) setDesktop(desktopInfo);
  }, [desktopInfo]);

  useEffect(() => {
    if (desktopInfo) return;
    let cancelled = false;
    getDesktopInfo().then((info) => {
      if (!cancelled) setDesktop(info);
    });
    return () => {
      cancelled = true;
    };
  }, [desktopInfo]);

  useEffect(() => {
    let cancelled = false;
    listAgentClients()
      .then((next) => {
        if (!cancelled) setAgents(next);
      })
      .catch(() => {
        if (!cancelled) setAgents([]);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const mcpSnippet = buildMcpConfigSnippet({
    kora_home: desktop?.kora_home || "D:\\kora_data",
    mcp_exe_path: desktop?.mcp_exe_path || "kora-mcp",
  });

  function finish() {
    markOnboardingDone();
    onClose();
  }

  async function browseFolder() {
    const picked = await pickFolder({ title: t("guide.chooseFolder") });
    if (picked) setFolderPath(picked);
  }

  async function importFirstFolder() {
    const path = folderPath.trim();
    if (!path || busy) return;
    setBusy(true);
    setError(null);
    try {
      const report = await client.importFolder({ path });
      setImportReport(report);
      setNotice(t("guide.importedOk", { count: report.imported }));
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function connectDetected(clientId: string) {
    if (busy || connectingRef.current) return;
    connectingRef.current = true;
    setConnectingId(clientId);
    setError(null);
    try {
      const result = await connectAgentClient(clientId);
      setAgents((current) =>
        current.map((item) => (item.id === result.client.id ? result.client : item)),
      );
      setNotice(t("guide.connectDone"));
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      connectingRef.current = false;
      setConnectingId(null);
    }
  }

  async function copyManual() {
    try {
      await copyToClipboard(mcpSnippet);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch (caught) {
      setError(friendlyError(caught, t));
    }
  }

  async function launchVoice() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const discovery = await discoverVoiceEngine();
      if (!discovery) {
        throw new Error(t("settings.desktopOnly"));
      }
      const recommended =
        discovery.models.find((model) => model.recommended) ?? discovery.models[0];
      if (!recommended) {
        throw new Error(t("settings.noModels"));
      }
      const status = await startVoiceEngine({
        model_path: recommended.path,
        repo_path: discovery.config.repo_path || discovery.default_repo_path,
        port: discovery.config.port || 18000,
      });
      setNotice(status.shared_instance ? t("guide.voiceSharedOk") : t("guide.voiceStartedOk"));
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  const currentIndex = TABS.indexOf(tab);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.32)] px-4 backdrop-blur-[8px]"
      onMouseDown={finish}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("guide.dialog")}
        className="w-full max-w-[660px] overflow-hidden rounded-2xl border border-line bg-card shadow-[0_28px_80px_rgba(0,0,0,0.24)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="flex items-start justify-between border-b border-line px-6 pt-5 pb-4">
          <div>
            <h1 className="text-[20px] font-semibold tracking-[-0.03em]">{t("guide.title")}</h1>
            <p className="mt-0.5 text-[13px] text-muted">{t("guide.subtitle")}</p>
          </div>
          <button type="button" aria-label={t("common.close")} className="btn-icon" onClick={finish}>
            <X size={16} strokeWidth={1.7} aria-hidden />
          </button>
        </div>

        <div className="border-b border-line bg-surface/70 px-6 py-2.5">
          <div className="seg-control" role="tablist" aria-label={t("guide.dialog")}>
            {TABS.map((id) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={tab === id}
                aria-pressed={tab === id}
                onClick={() => {
                  setTab(id);
                  setError(null);
                  setNotice(null);
                }}
                className="seg-item"
              >
                {t(`guide.tabs.${id}`)}
              </button>
            ))}
          </div>
        </div>

        <div className="min-h-[290px] px-6 py-5">
          {tab === "overview" && (
            <div className="flex flex-col gap-3">
              <p className="text-[13px] font-medium text-muted">{t("guide.overviewTitle")}</p>
              <div className="grid gap-3 sm:grid-cols-3">
                <GuideFeatureCard
                  icon={<FileText size={17} strokeWidth={1.65} aria-hidden />}
                  title={t("guide.cardNotesTitle")}
                  body={t("guide.cardNotesBody")}
                />
                <GuideFeatureCard
                  icon={<Brain size={17} strokeWidth={1.65} aria-hidden />}
                  title={t("guide.cardMemoryTitle")}
                  body={t("guide.cardMemoryBody")}
                />
                <GuideFeatureCard
                  icon={<Mic size={17} strokeWidth={1.65} aria-hidden />}
                  title={t("guide.cardVoiceTitle")}
                  body={t("guide.cardVoiceBody")}
                />
              </div>
            </div>
          )}

          {tab === "import" && (
            <div className="flex flex-col gap-4">
              <div className="flex items-start gap-3">
                <span className="grid h-9 w-9 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
                  <FolderInput size={18} strokeWidth={1.65} aria-hidden />
                </span>
                <div>
                  <h2 className="text-[15.5px] font-semibold tracking-[-0.02em]">
                    {t("guide.importTitle")}
                  </h2>
                  <p className="mt-1 text-[13px] leading-6 text-muted">{t("guide.importBody")}</p>
                </div>
              </div>
              <div className="flex gap-2">
                <input
                  aria-label={t("notes.folderPath")}
                  value={folderPath}
                  onChange={(event) => setFolderPath(event.target.value)}
                  placeholder="D:\notes"
                  className="field"
                />
                <button type="button" className="btn-quiet shrink-0" onClick={() => void browseFolder()}>
                  {t("common.browse")}
                </button>
              </div>
              <div className="flex items-center gap-3">
                <button
                  type="button"
                  className="btn-primary"
                  disabled={busy || !folderPath.trim()}
                  onClick={() => void importFirstFolder()}
                >
                  {busy ? t("notes.importing") : t("guide.importAction")}
                </button>
                {importReport && (
                  <span className="text-[12.5px] text-emerald">
                    {t("guide.importedOk", { count: importReport.imported })}
                  </span>
                )}
              </div>
            </div>
          )}

          {tab === "connect" && (
            <div className="flex flex-col gap-3.5">
              <div className="flex items-start gap-3">
                <span className="grid h-9 w-9 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
                  <Plug size={18} strokeWidth={1.65} aria-hidden />
                </span>
                <div>
                  <h2 className="text-[15.5px] font-semibold tracking-[-0.02em]">
                    {t("guide.connectTitle")}
                  </h2>
                  <p className="mt-1 text-[13px] leading-6 text-muted">{t("guide.connectBody")}</p>
                </div>
              </div>

              {agents.length > 0 ? (
                <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
                  {agents.map((agent) => (
                    <li
                      key={agent.id}
                      className="flex items-center justify-between gap-3 px-3.5 py-2.5"
                    >
                      <span className="text-[13.5px] font-medium">{agent.name}</span>
                      {agent.status === "connected" ? (
                        <span className="inline-flex items-center gap-1 text-[12px] font-medium text-emerald">
                          <Check size={13.5} strokeWidth={2} aria-hidden />
                          {t("settings.agentConnected")}
                        </span>
                      ) : (
                        <button
                          type="button"
                          className="btn-quiet py-1 text-[12px]"
                          disabled={Boolean(connectingId)}
                          onClick={() => void connectDetected(agent.id)}
                        >
                          {t("settings.agentConnect")}
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="text-[12.5px] text-muted">{t("settings.desktopOnly")}</p>
              )}

              <div>
                <button type="button" className="btn-quiet" onClick={() => void copyManual()}>
                  {copied ? t("common.copied") : t("guide.copyManual")}
                </button>
              </div>
            </div>
          )}

          {tab === "voice" && (
            <div className="flex flex-col gap-4">
              <div className="flex items-start gap-3">
                <span className="grid h-9 w-9 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
                  <Mic size={18} strokeWidth={1.65} aria-hidden />
                </span>
                <div>
                  <h2 className="text-[15.5px] font-semibold tracking-[-0.02em]">
                    {t("guide.voiceTitle")}
                  </h2>
                  <p className="mt-1 text-[13px] leading-6 text-muted">{t("guide.voiceBody")}</p>
                </div>
              </div>
              <div>
                <button
                  type="button"
                  className="btn-primary"
                  disabled={busy}
                  onClick={() => void launchVoice()}
                >
                  {t("guide.voiceStart")}
                </button>
              </div>
            </div>
          )}

          {error && (
            <p role="alert" className="mt-4 rounded-xl bg-amber/10 px-3.5 py-2 text-[12.5px] text-amber">
              {error}
            </p>
          )}
          {notice && (
            <p role="status" className="mt-4 rounded-xl bg-emerald/10 px-3.5 py-2 text-[12.5px] text-emerald">
              {notice}
            </p>
          )}
        </div>

        <footer className="flex items-center justify-between border-t border-line bg-surface px-6 py-3.5">
          <button
            type="button"
            className="btn-quiet"
            disabled={currentIndex === 0}
            onClick={() => setTab(TABS[Math.max(0, currentIndex - 1)])}
          >
            {t("common.back")}
          </button>
          <div className="flex items-center gap-2">
            {currentIndex < TABS.length - 1 ? (
              <button
                type="button"
                className="btn-primary"
                onClick={() => setTab(TABS[currentIndex + 1])}
              >
                {t("common.next")}
              </button>
            ) : (
              <button type="button" className="btn-primary" onClick={finish}>
                {t("common.finish")}
              </button>
            )}
          </div>
        </footer>
      </div>
    </div>
  );
}

function GuideFeatureCard({
  icon,
  title,
  body,
}: {
  icon: React.ReactNode;
  title: string;
  body: string;
}) {
  return (
    <div className="rounded-xl border border-line bg-surface p-4">
      <div className="mb-2.5 grid h-8 w-8 place-items-center rounded-lg bg-accent/10 text-accent">
        {icon}
      </div>
      <h3 className="text-[13.5px] font-semibold tracking-[-0.015em]">{title}</h3>
      <p className="mt-1.5 text-[12.5px] leading-[1.6] text-muted">{body}</p>
    </div>
  );
}
