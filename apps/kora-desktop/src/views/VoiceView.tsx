import { ChevronDown, Mic, Square, Upload, UserPlus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { KoraClient } from "../api/client";
import { discoverVoiceEngine, getVoiceEngineStatus } from "../api/desktop";
import type {
  AsrHealth,
  DenoiseMode,
  DiscoveredModel,
  NoteDetail,
  SpaceSummary,
  SpeakerDiagnostics,
  SpeakerProfileInfo,
  VoiceEngineStatus,
} from "../api/types";
import {
  AsrWebSocketClient,
  buildAsrWsUrl,
  INITIAL_ASR_LIVE_STATE,
  resolveAsrWsUrl,
  startMicPcm16Capture,
  type AsrLiveState,
} from "../api/wsAsr";
import { formatSpaceName, friendlyError, useI18n } from "../i18n";

interface VoiceViewProps {
  client: KoraClient;
  space: string | null;
  activeDocId?: string | null;
  spaces: SpaceSummary[];
  onOpenNote: (id: string) => void;
  onChanged: () => void;
  onOpenSettings?: () => void;
}

type CaptureMode = "live" | "batch";

interface Recorder {
  context: AudioContext;
  stream: MediaStream;
  processor: ScriptProcessorNode;
  source: MediaStreamAudioSourceNode;
  gain: GainNode;
  chunks: Float32Array[];
}

export function VoiceView({
  client,
  space,
  activeDocId,
  spaces,
  onOpenNote,
  onChanged,
  onOpenSettings,
}: VoiceViewProps) {
  const { t } = useI18n();
  const [mode, setMode] = useState<CaptureMode>("live");
  const [asrHealth, setAsrHealth] = useState<AsrHealth | null>(null);
  const [engineStatus, setEngineStatus] = useState<VoiceEngineStatus | null>(null);
  const [models, setModels] = useState<DiscoveredModel[]>([]);
  const [switchingTier, setSwitchingTier] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [hotwords, setHotwords] = useState("");
  const [termCount, setTermCount] = useState(0);
  const [glossaryOpen, setGlossaryOpen] = useState(false);
  const [voiceSpace, setVoiceSpace] = useState(space ?? "");
  const [speakers, setSpeakers] = useState<SpeakerProfileInfo[]>([]);
  const [speaker, setSpeaker] = useState("");
  const [enrollOpen, setEnrollOpen] = useState(false);
  const [denoise, setDenoise] = useState<DenoiseMode>("spectral");
  const [recording, setRecording] = useState(false);
  const [liveState, setLiveState] = useState<AsrLiveState>(INITIAL_ASR_LIVE_STATE);
  const [transcript, setTranscript] = useState("");
  const [original, setOriginal] = useState("");
  const [diagnostics, setDiagnostics] = useState<SpeakerDiagnostics | null>(null);
  const [savedNote, setSavedNote] = useState<NoteDetail | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const recorder = useRef<Recorder | null>(null);
  const wsClient = useRef<AsrWebSocketClient | null>(null);
  const stopMic = useRef<(() => void) | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setVoiceSpace(space ?? "");
  }, [space]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      client.getAsrHealth().catch(
        (): AsrHealth => ({
          reachable: false,
          asr_server_url: "http://127.0.0.1:18000",
          upstream: null,
        }),
      ),
      client
        .getGlossary({
          space: space ?? undefined,
          active_doc_id: activeDocId ?? undefined,
          budget_tokens: 200,
        })
        .catch(() => null),
      client.listSpeakers().catch(() => [] as SpeakerProfileInfo[]),
      getVoiceEngineStatus(),
      discoverVoiceEngine(),
    ]).then(([nextAsr, glossary, nextSpeakers, status, discovery]) => {
      if (cancelled) return;
      setAsrHealth(nextAsr);
      setPrompt(glossary?.prompt ?? "");
      setHotwords(glossary?.hotwords ?? "");
      setTermCount(glossary?.terms?.length ?? 0);
      setSpeakers(nextSpeakers);
      if (status) setEngineStatus(status);
      if (discovery) setModels(discovery.models);
    });
    return () => {
      cancelled = true;
    };
  }, [activeDocId, client, space]);

  useEffect(() => {
    return () => {
      teardownLive();
      stopRecorder(recorder.current);
      recorder.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount-only teardown
  }, []);

  const wsDisplay = resolveAsrWsUrl(asrHealth);
  const reachable = asrHealth?.reachable === true;
  const activeTier = detectActiveTier(asrHealth);
  const proModel = models.find((m) => m.tier === "pro");
  const fastModel = models.find((m) => m.tier === "fast");
  const canSwitchTier = reachable && Boolean(proModel && fastModel);
  const vramGb =
    typeof asrHealth?.vram_mb === "number" && asrHealth.vram_mb > 0
      ? `${(asrHealth.vram_mb / 1024).toFixed(1)} GB`
      : null;

  function applyTranscript(text: string) {
    const next = text.trim();
    if (!next) return;
    setTranscript(text);
    setOriginal(text);
  }

  function teardownLive() {
    stopMic.current?.();
    stopMic.current = null;
    wsClient.current?.close();
    wsClient.current = null;
  }

  async function switchTier(target: "pro" | "fast") {
    const chosen = target === "pro" ? proModel : fastModel;
    if (!chosen || switchingTier || activeTier === target) return;
    setSwitchingTier(true);
    setError(null);
    try {
      await client.switchAsrModel({
        model_path: chosen.path,
        model_name: chosen.display_name || chosen.name,
      });
      const refreshed = await client.getAsrHealth().catch(() => asrHealth);
      if (refreshed) setAsrHealth(refreshed);
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setSwitchingTier(false);
    }
  }

  async function startLiveStream() {
    setError(null);
    setNotice(null);
    setSavedNote(null);
    setDiagnostics(null);
    setLiveState({ ...INITIAL_ASR_LIVE_STATE, phase: "connecting" });
    let glossaryPrompt = prompt;
    try {
      const glossary = await client.getGlossary({
        space: voiceSpace.trim() || undefined,
        active_doc_id: activeDocId ?? undefined,
        budget_tokens: 100,
      });
      glossaryPrompt = glossary.prompt;
      setPrompt(glossaryPrompt);
      setHotwords(glossary.hotwords ?? "");
      setTermCount(glossary.terms?.length ?? 0);
    } catch {
      // Keep last known glossary terms.
    }
    // Live streaming passes a concise prompt without aggressive CTranslate2 hotword logit bias
    // to prevent hallucinated English tokens during short rolling windows or pauses.
    const url = buildAsrWsUrl(wsDisplay, {
      language: "zh",
      step_sec: activeTier === "pro" ? 1.0 : 0.7,
      prompt: glossaryPrompt.trim() || undefined,
      speaker_profile: speaker.trim() || undefined,
      denoise,
    });
    const stream = new AsrWebSocketClient(url, {
      onState: (state) => {
        setLiveState(state);
        if (state.phase === "final" && state.text.trim()) applyTranscript(state.text);
        if (state.phase === "error" && state.error) {
          setError(t("errors.asrUnreachable"));
        }
      },
      onError: () => {
        setError(t("errors.asrUnreachable"));
        stopMic.current?.();
        stopMic.current = null;
        setRecording(false);
      },
    });
    wsClient.current = stream;
    stream.connect();
    try {
      stopMic.current = await startMicPcm16Capture((pcm) => stream.sendPcm(pcm));
      setRecording(true);
    } catch (caught) {
      teardownLive();
      setLiveState({
        ...INITIAL_ASR_LIVE_STATE,
        phase: "error",
        error: friendlyError(caught, t),
      });
      setError(friendlyError(caught, t));
    }
  }

  async function stopLiveStream() {
    stopMic.current?.();
    stopMic.current = null;
    setRecording(false);
    const stream = wsClient.current;
    if (!stream) return;
    const finalsBefore = stream.finalCount;
    stream.eof();
    const started = Date.now();
    while (
      stream.isOpen &&
      stream.finalCount === finalsBefore &&
      stream.state.phase !== "error" &&
      Date.now() - started < 5000
    ) {
      await delay(80);
    }
    const finalText = stream.state.text || stream.state.committed;
    if (finalText.trim()) applyTranscript(finalText);
    stream.close();
    wsClient.current = null;
  }

  async function toggleRecording() {
    if (mode === "live") {
      if (recording) await stopLiveStream();
      else await startLiveStream();
      return;
    }
    if (recording) {
      const active = recorder.current;
      recorder.current = null;
      setRecording(false);
      if (!active) return;
      const rate = active.context.sampleRate;
      const merged = concatFloat32(active.chunks);
      stopRecorder(active);
      if (merged.length === 0) {
        setError(t("voice.noAudio"));
        return;
      }
      const samples = downsample(merged, rate, 16000);
      await transcribe(encodePcm16Wav(samples, 16000), "capture.wav");
      return;
    }
    try {
      recorder.current = await startBufferedRecorder();
      setRecording(true);
      setError(null);
    } catch {
      setError(t("voice.micUnavailable"));
    }
  }

  async function transcribe(file: Blob, filename: string) {
    setBusy(true);
    setNotice(null);
    setDiagnostics(null);
    try {
      const result = await client.transcribeAudio({
        file,
        filename,
        space: voiceSpace.trim() || undefined,
        active_doc_id: activeDocId ?? undefined,
        speaker_profile: speaker.trim() || undefined,
        denoise,
        glossary_postprocess: true,
        save_as_note: false,
      });
      applyTranscript(result.transcript);
      setSavedNote(result.saved_note);
      setDiagnostics(result.speaker_diagnostics ?? null);
      if (result.glossary_used) setPrompt(result.glossary_used);
      if (result.hotwords_used) setHotwords(result.hotwords_used);
      setError(null);
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function saveAsNote() {
    const body = transcript.trim();
    if (!body || busy) return;
    setBusy(true);
    try {
      const created = await client.createNote({
        title: titleFromTranscript(body),
        body,
        space: voiceSpace.trim() || "general",
        tags: ["voice"],
        source: "voice",
      });
      setSavedNote(created);
      setNotice(t("voice.savedNote"));
      setError(null);
      onChanged();
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  async function sendCorrection() {
    if (!original || transcript.trim() === original.trim() || busy) return;
    setBusy(true);
    try {
      await client.submitAsrFeedback({
        asr_raw: original,
        user_corrected: transcript.trim(),
        speaker_profile: speaker.trim() || undefined,
        domain: voiceSpace.trim() || undefined,
        prompt_used: prompt || undefined,
        doc_id: savedNote?.meta.id,
      });
      setNotice(t("voice.correctionSent"));
      setOriginal(transcript.trim());
      setError(null);
    } catch (caught) {
      setError(friendlyError(caught, t));
    } finally {
      setBusy(false);
    }
  }

  function handleSpeakerChange(next: string) {
    setSpeaker(next);
    if (next && denoise === "none") {
      setDenoise("spectral");
    }
  }

  function switchMode(next: CaptureMode) {
    if (next === mode || recording || busy) return;
    teardownLive();
    stopRecorder(recorder.current);
    recorder.current = null;
    setLiveState(INITIAL_ASR_LIVE_STATE);
    setMode(next);
  }

  const correctionReady = Boolean(original) && transcript.trim() !== original.trim();
  const statusBadgeText = !reachable
    ? t("voice.offlineBadge")
    : engineStatus?.shared_instance
      ? t("voice.sharedBadge")
      : t("voice.localBadge");

  return (
    <div className="h-full overflow-y-auto bg-canvas px-8 py-7">
      <div className="mx-auto flex max-w-[740px] flex-col gap-5">
        <header className="flex flex-wrap items-center justify-between gap-3">
          <h1 className="text-[23px] font-semibold tracking-[-0.03em]">{t("voice.title")}</h1>
          <div className="flex flex-wrap items-center gap-2">
            <span
              role="status"
              className={`pill ${reachable ? "text-emerald" : "text-muted"}`}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${reachable ? "bg-emerald" : "bg-subtle/50"}`}
                aria-hidden
              />
              {statusBadgeText}
              {vramGb ? ` · ${vramGb}` : ""}
            </span>
            {canSwitchTier && (
              <div className="seg-control" role="group" aria-label={t("settings.models")}>
                <button
                  type="button"
                  aria-pressed={activeTier === "fast"}
                  disabled={switchingTier || recording}
                  onClick={() => void switchTier("fast")}
                  className="seg-item"
                >
                  {switchingTier && activeTier !== "fast" ? t("voice.switching") : t("voice.tierFast")}
                </button>
                <button
                  type="button"
                  aria-pressed={activeTier === "pro"}
                  disabled={switchingTier || recording}
                  onClick={() => void switchTier("pro")}
                  className="seg-item"
                >
                  {switchingTier && activeTier !== "pro" ? t("voice.switching") : t("voice.tierPro")}
                </button>
              </div>
            )}
            {asrHealth && !reachable && onOpenSettings && (
              <button type="button" className="btn-quiet" onClick={onOpenSettings}>
                {t("voice.openSettings")}
              </button>
            )}
          </div>
        </header>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="seg-control" role="group" aria-label={t("voice.captureMode")}>
            <button
              type="button"
              aria-pressed={mode === "live"}
              disabled={recording || busy}
              onClick={() => switchMode("live")}
              className="seg-item"
            >
              {t("voice.liveStream")}
            </button>
            <button
              type="button"
              aria-pressed={mode === "batch"}
              disabled={recording || busy}
              onClick={() => switchMode("batch")}
              className="seg-item"
            >
              {t("voice.batchUpload")}
            </button>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              className={recording ? "btn-danger" : "btn-primary"}
              onClick={() => void toggleRecording()}
              disabled={busy}
            >
              {recording ? (
                <Square size={13.5} strokeWidth={1.8} aria-hidden />
              ) : (
                <Mic size={14} strokeWidth={1.7} aria-hidden />
              )}
              {recording ? t("voice.stopRecording") : t("voice.recordMic")}
            </button>
            {mode === "batch" && (
              <>
                <button
                  type="button"
                  className="btn-quiet"
                  onClick={() => fileRef.current?.click()}
                  disabled={busy}
                >
                  <Upload size={13.5} strokeWidth={1.65} aria-hidden />
                  {t("voice.uploadAudio")}
                </button>
                <input
                  ref={fileRef}
                  type="file"
                  accept=".wav,.m4a,.mp3,.flac,.webm,.ogg,audio/*"
                  className="hidden"
                  aria-label={t("voice.uploadAudioAria")}
                  onChange={(event) => {
                    const file = event.target.files?.[0];
                    event.target.value = "";
                    if (file) void transcribe(file, file.name);
                  }}
                />
              </>
            )}
          </div>
        </div>

        <section className="card grid gap-3 p-4 sm:grid-cols-3">
          <label className="text-[12px] text-muted">
            {t("voice.space")}
            <select
              aria-label={t("voice.space")}
              value={voiceSpace}
              onChange={(event) => setVoiceSpace(event.target.value)}
              className="field mt-1"
            >
              <option value="">{t("common.defaultSpace")}</option>
              {spaces.map((item) => (
                <option key={item.space} value={item.space}>
                  {formatSpaceName(item.space, t)}
                </option>
              ))}
            </select>
          </label>
          <div className="text-[12px] text-muted">
            <div className="flex items-center justify-between">
              <span>{t("voice.speaker")}</span>
              {reachable && (
                <button
                  type="button"
                  onClick={() => setEnrollOpen(true)}
                  className="inline-flex items-center gap-1 text-[11.5px] font-medium text-accent hover:underline"
                >
                  <UserPlus size={11.5} strokeWidth={1.7} aria-hidden />
                  {t("voice.enrollSpeaker")}
                </button>
              )}
            </div>
            <select
              aria-label={t("voice.speaker")}
              value={speaker}
              onChange={(event) => handleSpeakerChange(event.target.value)}
              className="field mt-1"
            >
              <option value="">{t("voice.speakerNone")}</option>
              {speakers.map((profile) => (
                <option key={profile.name} value={profile.name}>
                  {profile.name}
                </option>
              ))}
            </select>
          </div>
          <label className="text-[12px] text-muted">
            {t("voice.denoise")}
            <select
              aria-label={t("voice.denoise")}
              value={denoise}
              onChange={(event) => setDenoise(event.target.value as DenoiseMode)}
              className="field mt-1"
            >
              <option value="none">{t("voice.denoiseNone")}</option>
              <option value="spectral">{t("voice.denoiseSpectral")}</option>
            </select>
          </label>
        </section>

        <div className="flex flex-col gap-1.5 px-1 text-[12px] text-muted">
          <button
            type="button"
            aria-expanded={glossaryOpen}
            onClick={() => setGlossaryOpen((open) => !open)}
            className="flex items-center gap-1.5 self-start hover:text-ink"
          >
            <ChevronDown
              size={13.5}
              strokeWidth={1.7}
              className={`transition-transform ${glossaryOpen ? "" : "-rotate-90"}`}
              aria-hidden
            />
            <span>
              {termCount > 0
                ? t("voice.glossarySummary", { count: termCount })
                : t("voice.glossaryEmpty")}
            </span>
          </button>
          {glossaryOpen && (prompt || hotwords) && (
            <div className="rounded-xl border border-line bg-surface px-3.5 py-2.5 text-[12px] leading-6 text-muted">
              {prompt}
            </div>
          )}
        </div>

        {mode === "batch" && (
          <div
            className="rounded-2xl border border-dashed border-line bg-surface/60 px-4 py-8 text-center text-[13px] text-muted"
            onDragOver={(event) => event.preventDefault()}
            onDrop={(event) => {
              event.preventDefault();
              const file = event.dataTransfer.files[0];
              if (file) void transcribe(file, file.name);
            }}
          >
            {t("voice.dropAudio")}
          </div>
        )}

        {mode === "live" && (
          <section className="card p-5" aria-live="polite">
            <div className="mb-2 flex items-center justify-between">
              <span className="text-[12px] font-medium text-subtle">{t("voice.liveTranscript")}</span>
              {recording && (
                <span className="inline-flex items-center gap-1.5 text-[11.5px] font-medium text-amber">
                  <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-amber" />
                  {t("voice.listening")}
                </span>
              )}
            </div>
            <p className="min-h-[84px] text-[15px] leading-[1.75]">
              <span data-testid="asr-committed" className="text-ink">
                {liveState.committed}
              </span>
              <span data-testid="asr-tentative" className="italic text-muted">
                {liveState.tentative}
              </span>
              {!liveState.committed && !liveState.tentative && (
                <span className="text-subtle">
                  {recording || liveState.phase === "connecting"
                    ? t("voice.listening")
                    : t("voice.liveHint")}
                </span>
              )}
            </p>
          </section>
        )}

        {error && (
          <p role="alert" className="rounded-xl bg-amber/10 px-3.5 py-2.5 text-[13px] text-amber">
            {error}
          </p>
        )}

        {diagnostics && (diagnostics.kept !== null || diagnostics.rejected !== null) && (
          <p className="px-1 text-[12px] text-muted">
            {t("voice.speakerStats", {
              kept: diagnostics.kept ?? 0,
              rejected: diagnostics.rejected ?? 0,
            })}
          </p>
        )}

        {(transcript || original) && (
          <section className="card p-5">
            <div className="mb-2 flex items-center justify-between">
              <h2 className="text-[13px] font-semibold">{t("voice.transcript")}</h2>
              {savedNote && (
                <button
                  type="button"
                  className="text-[12.5px] font-medium text-accent hover:underline"
                  onClick={() => onOpenNote(savedNote.meta.id)}
                >
                  {t("voice.openSaved")}
                </button>
              )}
            </div>
            <textarea
              aria-label={t("voice.transcript")}
              value={transcript}
              onChange={(event) => {
                setTranscript(event.target.value);
                setNotice(null);
              }}
              className="field min-h-[124px] leading-7"
            />
            <div className="mt-3.5 flex flex-wrap items-center gap-2">
              <button
                type="button"
                className="btn-primary"
                disabled={busy || !transcript.trim()}
                onClick={() => void saveAsNote()}
              >
                {t("voice.saveAsNote")}
              </button>
              {correctionReady && (
                <button
                  type="button"
                  className="btn-quiet"
                  disabled={busy}
                  onClick={() => void sendCorrection()}
                >
                  {t("voice.sendCorrection")}
                </button>
              )}
              {notice && (
                <span role="status" className="ml-auto text-[12px] text-emerald">
                  {notice}
                </span>
              )}
            </div>
          </section>
        )}
      </div>

      {enrollOpen && (
        <EnrollSpeakerModal
          client={client}
          onClose={() => setEnrollOpen(false)}
          onEnrolled={(profile) => {
            setSpeakers((current) => [
              ...current.filter((item) => item.name !== profile.name),
              profile,
            ]);
            handleSpeakerChange(profile.name);
            setNotice(t("voice.enrollSaved", { name: profile.name }));
            setEnrollOpen(false);
          }}
        />
      )}
    </div>
  );
}

function EnrollSpeakerModal({
  client,
  onClose,
  onEnrolled,
}: {
  client: KoraClient;
  onClose: () => void;
  onEnrolled: (profile: SpeakerProfileInfo) => void;
}) {
  const { t } = useI18n();
  const [name, setName] = useState("");
  const [recording, setRecording] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const recRef = useRef<Recorder | null>(null);

  useEffect(() => {
    return () => {
      stopRecorder(recRef.current);
      recRef.current = null;
    };
  }, []);

  async function toggleSample() {
    if (recording) {
      const active = recRef.current;
      recRef.current = null;
      setRecording(false);
      if (!active) return;
      const rate = active.context.sampleRate;
      const merged = concatFloat32(active.chunks);
      stopRecorder(active);
      if (merged.length === 0) {
        setError(t("voice.noAudio"));
        return;
      }
      setBusy(true);
      setError(null);
      try {
        const wav = encodePcm16Wav(downsample(merged, rate, 16000), 16000);
        const profile = await client.enrollSpeaker(name.trim() || "me", wav, "sample.wav");
        onEnrolled(profile);
      } catch (caught) {
        setError(friendlyError(caught, t));
      } finally {
        setBusy(false);
      }
      return;
    }
    const resolvedName = name.trim() || "me";
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(resolvedName)) {
      setError(t("voice.enrollNameInvalid"));
      return;
    }
    try {
      recRef.current = await startBufferedRecorder();
      setRecording(true);
      setError(null);
    } catch {
      setError(t("voice.micUnavailable"));
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-[rgba(0,0,0,0.28)] px-4 backdrop-blur-[6px]"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("voice.enrollTitle")}
        className="w-full max-w-[420px] rounded-2xl border border-line bg-card p-5 shadow-[0_24px_70px_rgba(0,0,0,0.22)]"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 className="text-[16px] font-semibold tracking-[-0.02em]">{t("voice.enrollTitle")}</h2>
            <p className="mt-1 text-[12.5px] leading-5 text-muted">{t("voice.enrollHint")}</p>
          </div>
          <button type="button" aria-label={t("common.close")} className="btn-icon" onClick={onClose}>
            <X size={15} strokeWidth={1.7} aria-hidden />
          </button>
        </div>
        <div className="mt-4 flex flex-col gap-3">
          <label className="text-[12px] text-muted">
            {t("voice.enrollName")}
            <input
              aria-label={t("voice.enrollName")}
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={t("voice.enrollNamePlaceholder")}
              className="field mt-1"
            />
          </label>
          {error && <p role="alert" className="text-[12.5px] text-amber">{error}</p>}
          <div className="mt-1 flex justify-end gap-2">
            <button type="button" className="btn-quiet" onClick={onClose}>
              {t("common.cancel")}
            </button>
            <button
              type="button"
              className={recording ? "btn-danger" : "btn-primary"}
              disabled={busy}
              onClick={() => void toggleSample()}
            >
              {recording ? t("voice.enrollStop") : t("voice.enrollRecord")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function detectActiveTier(health: AsrHealth | null): "pro" | "fast" | null {
  const probe = `${health?.model ?? ""} ${health?.model_path ?? ""}`.toLowerCase();
  if (!probe.trim()) return null;
  if (probe.includes("turbo") || probe.includes("v5") || probe.includes("exp10")) return "fast";
  if (probe.includes("large-v3") || probe.includes("v6") || probe.includes("exp13")) return "pro";
  return null;
}

async function startBufferedRecorder(): Promise<Recorder> {
  const AudioCtx =
    window.AudioContext ??
    (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx || !navigator.mediaDevices?.getUserMedia) {
    throw new Error("Microphone unavailable");
  }
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  const context = new AudioCtx();
  const source = context.createMediaStreamSource(stream);
  const processor = context.createScriptProcessor(4096, 1, 1);
  const gain = context.createGain();
  gain.gain.value = 0;
  const chunks: Float32Array[] = [];
  processor.onaudioprocess = (event) => {
    chunks.push(new Float32Array(event.inputBuffer.getChannelData(0)));
  };
  source.connect(processor);
  processor.connect(gain);
  gain.connect(context.destination);
  return { context, stream, processor, source, gain, chunks };
}

function stopRecorder(recorder: Recorder | null) {
  if (!recorder) return;
  recorder.processor.onaudioprocess = null;
  try {
    recorder.source.disconnect();
    recorder.processor.disconnect();
    recorder.gain.disconnect();
  } catch {
    // Nodes may already be disconnected during teardown.
  }
  for (const track of recorder.stream.getTracks()) track.stop();
  void recorder.context.close();
}

function concatFloat32(chunks: Float32Array[]): Float32Array {
  const length = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const merged = new Float32Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.length;
  }
  return merged;
}

function downsample(input: Float32Array, inputRate: number, outputRate: number): Float32Array {
  if (inputRate === outputRate) return input;
  const ratio = inputRate / outputRate;
  const length = Math.max(1, Math.floor(input.length / ratio));
  const output = new Float32Array(length);
  for (let index = 0; index < length; index += 1) {
    const start = Math.floor(index * ratio);
    const end = Math.min(input.length, Math.floor((index + 1) * ratio));
    let sum = 0;
    let count = 0;
    for (let sample = start; sample < end; sample += 1) {
      sum += input[sample] ?? 0;
      count += 1;
    }
    output[index] = count === 0 ? 0 : sum / count;
  }
  return output;
}

export function encodePcm16Wav(samples: Float32Array, sampleRate: number): Blob {
  const buffer = new ArrayBuffer(44 + samples.length * 2);
  const view = new DataView(buffer);
  writeAscii(view, 0, "RIFF");
  view.setUint32(4, 36 + samples.length * 2, true);
  writeAscii(view, 8, "WAVE");
  writeAscii(view, 12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeAscii(view, 36, "data");
  view.setUint32(40, samples.length * 2, true);
  let offset = 44;
  for (let index = 0; index < samples.length; index += 1) {
    const sample = Math.max(-1, Math.min(1, samples[index] ?? 0));
    view.setInt16(offset, sample < 0 ? sample * 0x8000 : sample * 0x7fff, true);
    offset += 2;
  }
  return new Blob([buffer], { type: "audio/wav" });
}

function writeAscii(view: DataView, offset: number, value: string) {
  for (let index = 0; index < value.length; index += 1) {
    view.setUint8(offset + index, value.charCodeAt(index));
  }
}

function titleFromTranscript(text: string): string {
  const line = text.trim().split(/\r?\n/, 1)[0] ?? "Voice note";
  return line.slice(0, 72) || "Voice note";
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => {
    window.setTimeout(resolve, ms);
  });
}
