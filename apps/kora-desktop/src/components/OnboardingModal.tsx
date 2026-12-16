import { useEffect, useRef, useState, type ReactNode } from "react";
import { copyToClipboard, errorMessage, type KoraClient } from "../api/client";
import {
  buildCursorMcpSnippet,
  connectAgentClient,
  discoverVoiceEngine,
  getDesktopInfo,
  listAgentClients,
  pickFolder,
  startVoiceEngine,
} from "../api/desktop";
import type { AgentClientInfo, DesktopInfo, FolderImportReport } from "../api/types";
import {
  ACCENT_COLORS,
  ACCENT_PRESETS,
  markOnboardingDone,
  useI18n,
  type AccentPreset,
  type Locale,
  type ThemeMode,
} from "../i18n";

interface OnboardingModalProps {
  client: KoraClient;
  desktopInfo?: DesktopInfo | null;
  theme: ThemeMode;
  onThemeChange: (theme: ThemeMode) => void;
  onChanged: () => void;
  onClose: () => void;
}

export function OnboardingModal({
  client,
  desktopInfo,
  theme,
  onThemeChange,
  onChanged,
  onClose,
}: OnboardingModalProps) {
  const { locale, setLocale, accent, setAccent, t } = useI18n();
  const [step, setStep] = useState(1);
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

  const mcpSnippet = buildCursorMcpSnippet({
    kora_home: desktop?.kora_home || "D:\\kora_data",
    mcp_exe_path: desktop?.mcp_exe_path || "kora-mcp.exe",
  });

  function finish() {
    markOnboardingDone();
    onClose();
  }

  async function connectDetected(clientId: string) {
    if (busy || connectingRef.current) return;
    connectingRef.current = true;
    setConnectingId(clientId);
    setError(null);
    try {
      const result = await connectAgentClient(clientId);
      setAgents((current) => current.map((item) => (item.id === result.client.id ? result.client : item)));
      setNotice(
        result.backup_path
          ? t("settings.connectOkBackup", { name: result.client.name })
          : t("settings.connectOk", { name: result.client.name }),
      );
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      connectingRef.current = false;
      setConnectingId(null);
    }
  }

  async function copyMcp() {
    try {
      await copyToClipboard(mcpSnippet);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch (caught) {
      setError(errorMessage(caught));
    }
  }

  async function browseFolder() {
    const picked = await pickFolder({ title: t("onboarding.chooseFolder") });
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
      setNotice(t("onboarding.importedOk", { count: report.imported }));
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  async function launchVoice() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const discovery = await discoverVoiceEngine();
      if (!discovery) {
        throw new Error("Voice engine control requires the Kora desktop app.");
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
      setNotice(t("onboarding.voiceOk", { port: status.port }));
      onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-[rgba(15,23,42,0.32)] px-4 pt-[8vh] backdrop-blur-[3px]"
      onMouseDown={(event) => event.target === event.currentTarget && finish()}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("onboarding.dialog")}
        className="flex w-full max-w-[560px] flex-col overflow-hidden rounded-2xl border border-line bg-card shadow-[0_28px_90px_rgba(15,23,42,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <header className="border-b border-line px-6 py-5">
          <p className="text-[11px] font-semibold uppercase tracking-[0.12em] text-muted">
            {t("onboarding.kicker")}
          </p>
          <h1 className="mt-1 text-[22px] font-semibold tracking-[-0.03em]">{t("onboarding.title")}</h1>
          <p className="mt-1 text-[13px] leading-5 text-muted">{t("onboarding.subtitle")}</p>
          <div className="mt-4 flex items-center gap-2">
            {[1, 2, 3].map((item) => (
              <span
                key={item}
                className={`h-1.5 flex-1 rounded-full ${item <= step ? "bg-accent" : "bg-canvas"}`}
                aria-hidden
              />
            ))}
          </div>
          <p className="mt-2 text-[11px] text-muted">{t("onboarding.stepOf", { n: step })}</p>
        </header>

        <div className="min-h-[280px] px-6 py-5">
          {step === 1 && (
            <StepLook
              locale={locale}
              setLocale={setLocale}
              theme={theme}
              onThemeChange={onThemeChange}
              accent={accent}
              setAccent={setAccent}
            />
          )}
          {step === 2 && (
            <StepWalkthrough
              snippet={mcpSnippet}
              copied={copied}
              onCopy={() => void copyMcp()}
              agents={agents}
              connectingId={connectingId}
              onConnect={(id) => void connectDetected(id)}
            />
          )}
          {step === 3 && (
            <StepQuickStart
              folderPath={folderPath}
              onFolderPath={setFolderPath}
              onBrowse={() => void browseFolder()}
              onImport={() => void importFirstFolder()}
              onLaunch={() => void launchVoice()}
              busy={busy}
              importReport={importReport}
            />
          )}
          {notice && (
            <p role="status" className="mt-4 text-[12px] text-emerald">
              {notice}
            </p>
          )}
          {error && (
            <p role="alert" className="mt-3 text-[12px] text-amber">
              {error}
            </p>
          )}
        </div>

        <footer className="flex items-center justify-between border-t border-line px-6 py-3">
          <button type="button" className="btn-quiet" onClick={finish}>
            {t("common.skip")}
          </button>
          <div className="flex gap-2">
            {step > 1 && (
              <button type="button" className="btn-quiet" onClick={() => setStep((value) => value - 1)}>
                {t("common.back")}
              </button>
            )}
            {step < 3 ? (
              <button type="button" className="btn-primary" onClick={() => setStep((value) => value + 1)}>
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

function StepLook({
  locale,
  setLocale,
  theme,
  onThemeChange,
  accent,
  setAccent,
}: {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  theme: ThemeMode;
  onThemeChange: (theme: ThemeMode) => void;
  accent: AccentPreset;
  setAccent: (accent: AccentPreset) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="flex flex-col gap-5">
      <div>
        <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("onboarding.step1Title")}</h2>
        <p className="mt-1 text-[13px] leading-5 text-muted">{t("onboarding.step1Hint")}</p>
      </div>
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
      </fieldset>
    </div>
  );
}

function StepWalkthrough({
  snippet,
  copied,
  onCopy,
  agents,
  connectingId,
  onConnect,
}: {
  snippet: string;
  copied: boolean;
  onCopy: () => void;
  agents: AgentClientInfo[];
  connectingId: string | null;
  onConnect: (clientId: string) => void;
}) {
  const { t } = useI18n();
  const detected = agents.filter((agent) => agent.status !== "not_found");
  return (
    <div className="flex flex-col gap-3">
      <div>
        <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("onboarding.step2Title")}</h2>
        <p className="mt-1 text-[13px] leading-5 text-muted">{t("onboarding.step2Hint")}</p>
      </div>
      <WalkCard title={t("onboarding.cardNotesTitle")} body={t("onboarding.cardNotesBody")} />
      <WalkCard title={t("onboarding.cardVoiceTitle")} body={t("onboarding.cardVoiceBody")} />
      <WalkCard title={t("onboarding.cardMcpTitle")} body={t("onboarding.cardMcpBody")}>
        {detected.length > 0 && (
          <div className="mt-2 flex flex-wrap gap-1.5">
            {detected.map((agent) => (
              <button
                key={agent.id}
                type="button"
                className="btn-quiet"
                disabled={agent.status === "connected" || connectingId !== null}
                onClick={() => onConnect(agent.id)}
              >
                {agent.name}
                {" · "}
                {agent.status === "connected" ? t("settings.agentConnected") : t("onboarding.connectAgent")}
              </button>
            ))}
          </div>
        )}
        <pre className="mt-2 max-h-[120px] overflow-auto rounded-lg bg-canvas px-3 py-2 text-[11px] leading-5">
          {snippet}
        </pre>
        <button type="button" className="btn-quiet mt-2" onClick={onCopy}>
          {copied ? t("common.copied") : t("onboarding.copyMcp")}
        </button>
      </WalkCard>
    </div>
  );
}

function StepQuickStart({
  folderPath,
  onFolderPath,
  onBrowse,
  onImport,
  onLaunch,
  busy,
  importReport,
}: {
  folderPath: string;
  onFolderPath: (value: string) => void;
  onBrowse: () => void;
  onImport: () => void;
  onLaunch: () => void;
  busy: boolean;
  importReport: FolderImportReport | null;
}) {
  const { t } = useI18n();
  return (
    <div className="flex flex-col gap-4">
      <div>
        <h2 className="text-[15px] font-semibold tracking-[-0.02em]">{t("onboarding.step3Title")}</h2>
        <p className="mt-1 text-[13px] leading-5 text-muted">{t("onboarding.step3Hint")}</p>
      </div>
      <section className="rounded-xl border border-line bg-canvas px-4 py-3">
        <h3 className="text-[13px] font-semibold">{t("onboarding.importTitle")}</h3>
        <p className="mt-1 text-[12px] leading-5 text-muted">{t("onboarding.importBody")}</p>
        <div className="mt-3 flex gap-2">
          <input
            aria-label={t("notes.folderPath")}
            value={folderPath}
            onChange={(event) => onFolderPath(event.target.value)}
            placeholder="D:\Notes\ObsidianVault"
            className="field"
          />
          <button type="button" className="btn-quiet shrink-0" onClick={onBrowse}>
            {t("common.browse")}
          </button>
        </div>
        <button
          type="button"
          className="btn-primary mt-3"
          disabled={busy || !folderPath.trim()}
          onClick={onImport}
        >
          {t("onboarding.importAction")}
        </button>
        {importReport && (
          <p className="mt-2 text-[12px] text-muted">
            {importReport.imported} / {importReport.skipped_unchanged} / {importReport.failed}
          </p>
        )}
      </section>
      <section className="rounded-xl border border-line bg-canvas px-4 py-3">
        <h3 className="text-[13px] font-semibold">{t("onboarding.voiceTitle")}</h3>
        <p className="mt-1 text-[12px] leading-5 text-muted">{t("onboarding.voiceBody")}</p>
        <button type="button" className="btn-primary mt-3" disabled={busy} onClick={onLaunch}>
          {t("onboarding.voiceAction")}
        </button>
      </section>
    </div>
  );
}

function WalkCard({
  title,
  body,
  children,
}: {
  title: string;
  body: string;
  children?: ReactNode;
}) {
  return (
    <article className="rounded-xl border border-line bg-canvas px-4 py-3">
      <h3 className="text-[13px] font-semibold">{title}</h3>
      <p className="mt-1 text-[12px] leading-5 text-muted">{body}</p>
      {children}
    </article>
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
