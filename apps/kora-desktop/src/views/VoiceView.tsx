import { Mic, Square, Upload } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { AsrHealth, DenoiseMode, HealthResponse, NoteDetail, SpaceSummary } from "../api/types";
import { useI18n, type TranslateFn } from "../i18n";
import {
  AsrWebSocketClient,
  buildAsrWsUrl,
  INITIAL_ASR_LIVE_STATE,
  resolveAsrWsUrl,
  startMicPcm16Capture,
  type AsrLiveState,
} from "../api/wsAsr";

interface VoiceViewProps {
  client: KoraClient;
  space: string | null;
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

export function VoiceView({ client, space, spaces, onOpenNote, onChanged, onOpenSettings }: VoiceViewProps) {
  const { t } = useI18n();
  const [mode, setMode] = useState<CaptureMode>("live");
  const [vaultHealth, setVaultHealth] = useState<HealthResponse | null>(null);
  const [asrHealth, setAsrHealth] = useState<AsrHealth | null>(null);
  const [prompt, setPrompt] = useState("");
  const [voiceSpace, setVoiceSpace] = useState(space ?? "");
  const [speaker, setSpeaker] = useState("");
  const [denoise, setDenoise] = useState<DenoiseMode>("none");
  const [recording, setRecording] = useState(false);
  const [liveState, setLiveState] = useState<AsrLiveState>(INITIAL_ASR_LIVE_STATE);
  const [transcript, setTranscript] = useState("");
  const [original, setOriginal] = useState("");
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
      client.getHealth().catch(() => null),
      client.getAsrHealth().catch(
        (): AsrHealth => ({
          reachable: false,
          asr_server_url: "http://127.0.0.1:8000",
          upstream: null,
        }),
      ),
      client.getGlossary({ space: space ?? undefined, budget_tokens: 180 }).catch(() => null),
    ]).then(([nextVault, nextAsr, glossary]) => {
      if (cancelled) return;
      setVaultHealth(nextVault);
      setAsrHealth(nextAsr);
      setPrompt(glossary?.prompt ?? "");
    });
    return () => {
      cancelled = true;
    };
  }, [client, space]);

  useEffect(() => {
    return () => {
      teardownLive();
      stopRecorder(recorder.current);
      recorder.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- unmount-only teardown
  }, []);

  const wsDisplay = resolveAsrWsUrl(asrHealth ?? vaultHealth);
  const reachable = asrHealth?.reachable === true;
  const liveConnected =
    liveState.phase === "ready" || liveState.phase === "partial" || liveState.phase === "final";
  const connection = liveConnectionStatus(
    {
      reachable,
      checking: asrHealth === null,
      connecting: liveState.phase === "connecting",
      connected: liveConnected || (reachable && liveState.phase !== "error"),
      wsUrl: wsDisplay,
    },
    t,
  );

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

  async function startLiveStream() {
    setError(null);
    setNotice(null);
    setSavedNote(null);
    setLiveState({ ...INITIAL_ASR_LIVE_STATE, phase: "connecting" });
    let glossaryPrompt = prompt;
    try {
      const glossary = await client.getGlossary({
        space: voiceSpace.trim() || undefined,
        budget_tokens: 180,
      });
      glossaryPrompt = glossary.prompt;
      setPrompt(glossaryPrompt);
    } catch {
      // Keep the last glossary prompt if the vault is briefly unreachable.
    }
    const url = buildAsrWsUrl(wsDisplay, {
      language: "zh",
      step_sec: 0.6,
      prompt: glossaryPrompt.trim() || undefined,
      speaker_profile: speaker.trim() || undefined,
      denoise,
    });
    const stream = new AsrWebSocketClient(url, {
      onState: (state) => {
        setLiveState(state);
        if (state.phase === "final") applyTranscript(state.text);
        if (state.phase === "error" && state.error) setError(state.error);
      },
      onError: (caught) => {
        setError(caught.message);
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
      setLiveState({ ...INITIAL_ASR_LIVE_STATE, phase: "error", error: errorMessage(caught) });
      setError(errorMessage(caught));
    }
  }

  async function stopLiveStream() {
    stopMic.current?.();
    stopMic.current = null;
    setRecording(false);
    const stream = wsClient.current;
    stream?.flush();
    const started = Date.now();
    while (
      stream &&
      stream.state.phase !== "final" &&
      stream.state.phase !== "error" &&
      Date.now() - started < 1600
    ) {
      await delay(80);
    }
    const state = stream?.state;
    if (state?.text) applyTranscript(state.text);
    stream?.close();
    wsClient.current = null;
  }

  async function toggleRecording() {
    if (mode === "live") {
      if (recording) {
        await stopLiveStream();
        return;
      }
      await startLiveStream();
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
    const AudioCtx =
      window.AudioContext ??
      (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx || !navigator.mediaDevices?.getUserMedia) {
      setError(t("voice.micUnavailable"));
      return;
    }
    try {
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
      recorder.current = { context, stream, processor, source, gain, chunks };
      setRecording(true);
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
    }
  }

  async function transcribe(file: Blob, filename: string) {
    setBusy(true);
    setNotice(null);
    try {
      const result = await client.transcribeAudio({
        file,
        filename,
        space: voiceSpace.trim() || undefined,
        speaker_profile: speaker.trim() || undefined,
        denoise,
        save_as_note: false,
      });
      applyTranscript(result.transcript);
      setSavedNote(result.saved_note);
      if (result.glossary_used) setPrompt(result.glossary_used);
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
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
      setError(errorMessage(caught));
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
      });
      setNotice(t("voice.correctionSent"));
      setOriginal(transcript.trim());
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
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

  const showLivePane = mode === "live";
  const correctionReady = Boolean(original) && transcript.trim() !== original.trim();

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto flex max-w-3xl flex-col gap-5">
        <header>
          <h1 className="text-[26px] font-semibold tracking-[-0.03em]">{t("voice.title")}</h1>
          <p className="mt-1 text-[13px] text-muted">
            {t("voice.subtitle")}
          </p>
        </header>
        <section className="card flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div>
            <div className="text-[13px] font-medium">whisper-cs-asr</div>
            <div className="text-[12px] text-muted">{asrHealth?.asr_server_url ?? "127.0.0.1:8000"}</div>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {vaultHealth?.embedder_model && (
              <span className="pill" aria-label={t("voice.embedderModel")}>
                {vaultHealth.embedder_model}
              </span>
            )}
            <span
              role="status"
              aria-label={connection.aria}
              className={`pill ${connection.online ? "text-emerald" : "text-muted"}`}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${connection.online ? "bg-emerald" : "bg-slate-400"}`}
                aria-hidden
              />
              {connection.text}
            </span>
            {asrHealth && !asrHealth.reachable && onOpenSettings && (
              <button type="button" className="btn-primary" onClick={onOpenSettings}>
                {t("voice.openSettings")}
              </button>
            )}
          </div>
        </section>
        <div className="flex rounded-lg border border-line p-0.5 self-start" role="group" aria-label={t("voice.captureMode")}>
          <ModeToggle current={mode} id="live" onClick={switchMode} disabled={recording || busy}>
            {t("voice.liveStream")}
          </ModeToggle>
          <ModeToggle current={mode} id="batch" onClick={switchMode} disabled={recording || busy}>
            {t("voice.batchUpload")}
          </ModeToggle>
        </div>
        <section>
          <h2 className="text-[13px] font-semibold">{t("voice.glossary")}</h2>
          <pre className="mt-2 whitespace-pre-wrap rounded-xl border border-line bg-card px-3 py-3 text-[13px] leading-6">
            {prompt || t("voice.glossaryEmpty")}
          </pre>
        </section>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="text-[12px] text-muted">
            {t("voice.space")}
            <input
              aria-label={t("voice.voiceSpace")}
              list="kora-voice-spaces"
              value={voiceSpace}
              onChange={(event) => setVoiceSpace(event.target.value)}
              className="field mt-1"
            />
            <datalist id="kora-voice-spaces">
              {spaces.map((item) => (
                <option key={item.space} value={item.space} />
              ))}
            </datalist>
          </label>
          <label className="text-[12px] text-muted">
            {t("voice.speaker")}
            <input
              aria-label={t("voice.speaker")}
              value={speaker}
              onChange={(event) => setSpeaker(event.target.value)}
              placeholder="author"
              className="field mt-1"
            />
          </label>
          <label className="text-[12px] text-muted">
            {t("voice.denoise")}
            <select
              aria-label={t("voice.denoise")}
              value={denoise}
              onChange={(event) => setDenoise(event.target.value as DenoiseMode)}
              className="field mt-1"
            >
              <option value="none">none</option>
              <option value="spectral">spectral</option>
            </select>
          </label>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-primary" onClick={() => void toggleRecording()} disabled={busy}>
            {recording ? <Square size={14} strokeWidth={1.5} aria-hidden /> : <Mic size={14} strokeWidth={1.5} aria-hidden />}
            {recording ? t("voice.stopRecording") : t("voice.recordMic")}
          </button>
          {mode === "batch" && (
            <>
              <button type="button" className="btn-quiet" onClick={() => fileRef.current?.click()} disabled={busy}>
                <Upload size={14} strokeWidth={1.5} aria-hidden />
                {t("voice.uploadAudio")}
              </button>
              <input
                ref={fileRef}
                type="file"
                accept=".wav,.m4a,.mp3,audio/wav,audio/mpeg,audio/mp4"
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
        {mode === "batch" && (
          <div
            className="rounded-xl border border-dashed border-line px-4 py-6 text-center text-[13px] text-muted"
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
        {showLivePane && (
          <section className="card p-4" aria-live="polite">
            <h2 className="text-[13px] font-semibold">{t("voice.liveTranscript")}</h2>
            <p className="mt-2 min-h-[72px] text-[15px] leading-7">
              <span data-testid="asr-committed" className="text-ink">
                {liveState.committed}
              </span>
              <span data-testid="asr-tentative" className="italic text-muted">
                {liveState.tentative}
              </span>
              {!liveState.committed && !liveState.tentative && (
                <span className="text-muted">
                  {recording || liveState.phase === "connecting"
                    ? t("voice.listening")
                    : t("voice.liveHint")}
                </span>
              )}
            </p>
          </section>
        )}
        {error && (
          <p role="alert" className="text-[13px] text-amber">
            {error}
          </p>
        )}
        {(transcript || original) && (
          <section className="card p-4">
            <h2 className="text-[13px] font-semibold">{t("voice.transcript")}</h2>
            <textarea
              aria-label={t("voice.transcript")}
              value={transcript}
              onChange={(event) => {
                setTranscript(event.target.value);
                setNotice(null);
              }}
              className="field mt-2 min-h-[120px]"
            />
            {savedNote && (
              <button type="button" className="mt-2 text-[13px] text-accent" onClick={() => onOpenNote(savedNote.meta.id)}>
                {t("voice.openSaved")}
              </button>
            )}
            <div className="mt-4 flex flex-wrap gap-2">
              <button type="button" className="btn-primary" disabled={busy || !transcript.trim()} onClick={() => void saveAsNote()}>
                {t("voice.saveAsNote")}
              </button>
              <button
                type="button"
                className="btn-quiet"
                disabled={busy || !correctionReady}
                onClick={() => void sendCorrection()}
              >
                {t("voice.sendCorrection")}
              </button>
            </div>
            {notice && (
              <p role="status" className="mt-2 text-[12px] text-emerald">
                {notice}
              </p>
            )}
          </section>
        )}
      </div>
    </div>
  );
}

function ModeToggle({
  current,
  id,
  onClick,
  disabled,
  children,
}: {
  current: CaptureMode;
  id: CaptureMode;
  onClick: (mode: CaptureMode) => void;
  disabled: boolean;
  children: string;
}) {
  const active = current === id;
  return (
    <button
      type="button"
      aria-pressed={active}
      disabled={disabled}
      onClick={() => onClick(id)}
      className={`rounded-md px-3 py-1.5 text-[12px] font-semibold ${active ? "bg-canvas text-ink" : "text-muted"}`}
    >
      {children}
    </button>
  );
}

function liveConnectionStatus(
  input: {
    reachable: boolean;
    checking: boolean;
    connecting: boolean;
    connected: boolean;
    wsUrl: string;
  },
  t: TranslateFn,
): { text: string; aria: string; online: boolean } {
  if (input.connecting) {
    return { text: t("voice.connecting"), aria: t("voice.connectingAria"), online: false };
  }
  if (input.connected) {
    const connected = t("voice.connected", { url: input.wsUrl });
    return { text: connected, aria: connected, online: true };
  }
  if (input.checking) {
    return { text: t("voice.checking"), aria: t("voice.checkingAria"), online: false };
  }
  if (input.reachable) {
    const connected = t("voice.connected", { url: input.wsUrl });
    return { text: connected, aria: connected, online: true };
  }
  return { text: t("voice.offline"), aria: t("voice.offlineAria"), online: false };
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
