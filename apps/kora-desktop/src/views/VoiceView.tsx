import { Mic, Square, Upload } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { errorMessage, type KoraClient } from "../api/client";
import type { AsrHealth, DenoiseMode, NoteDetail, SpaceSummary } from "../api/types";

interface VoiceViewProps {
  client: KoraClient;
  space: string | null;
  spaces: SpaceSummary[];
  onOpenNote: (id: string) => void;
}

interface Recorder {
  context: AudioContext;
  stream: MediaStream;
  processor: ScriptProcessorNode;
  source: MediaStreamAudioSourceNode;
  gain: GainNode;
  chunks: Float32Array[];
}

export function VoiceView({ client, space, spaces, onOpenNote }: VoiceViewProps) {
  const [health, setHealth] = useState<AsrHealth | null>(null);
  const [prompt, setPrompt] = useState("");
  const [voiceSpace, setVoiceSpace] = useState(space ?? "");
  const [speaker, setSpeaker] = useState("");
  const [denoise, setDenoise] = useState<DenoiseMode>("none");
  const [saveAsNote, setSaveAsNote] = useState(true);
  const [recording, setRecording] = useState(false);
  const [transcript, setTranscript] = useState("");
  const [original, setOriginal] = useState("");
  const [savedNote, setSavedNote] = useState<NoteDetail | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const recorder = useRef<Recorder | null>(null);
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
          asr_server_url: "http://127.0.0.1:8000",
          upstream: null,
        }),
      ),
      client.getGlossary({ space: space ?? undefined, budget_tokens: 180 }).catch(() => null),
    ]).then(([nextHealth, glossary]) => {
      if (cancelled) return;
      setHealth(nextHealth);
      setPrompt(glossary?.prompt ?? "");
    });
    return () => {
      cancelled = true;
    };
  }, [client, space]);

  useEffect(() => {
    return () => {
      stopRecorder(recorder.current);
      recorder.current = null;
    };
  }, []);

  async function toggleRecording() {
    if (recording) {
      const active = recorder.current;
      recorder.current = null;
      setRecording(false);
      if (!active) return;
      const rate = active.context.sampleRate;
      const merged = concatFloat32(active.chunks);
      stopRecorder(active);
      if (merged.length === 0) {
        setError("No audio captured.");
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
      setError("Microphone is unavailable in this environment.");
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
        save_as_note: saveAsNote,
      });
      setTranscript(result.transcript);
      setOriginal(result.transcript);
      setSavedNote(result.saved_note);
      if (result.glossary_used) setPrompt(result.glossary_used);
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  async function sendCorrection() {
    if (!original || transcript.trim() === original.trim()) return;
    setBusy(true);
    try {
      await client.submitAsrFeedback({
        asr_raw: original,
        user_corrected: transcript.trim(),
        speaker_profile: speaker.trim() || undefined,
        domain: voiceSpace.trim() || undefined,
      });
      setNotice("Correction sent to the local ASR flywheel.");
      setOriginal(transcript.trim());
      setError(null);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  }

  const reachable = health?.reachable === true;
  const offline = health !== null && !health.reachable;

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto flex max-w-3xl flex-col gap-5">
        <header>
          <h1 className="text-[26px] font-semibold tracking-[-0.03em]">Voice Capture</h1>
          <p className="mt-1 text-[13px] text-muted">Local whisper-cs-asr, with the Kora glossary injected as the prompt.</p>
        </header>
        <section className="card flex items-center justify-between gap-3 px-4 py-3">
          <div>
            <div className="text-[13px] font-medium">whisper-cs-asr</div>
            <div className="text-[12px] text-muted">{health?.asr_server_url ?? "127.0.0.1:8000"}</div>
          </div>
          <span
            role="status"
            aria-label={
              health === null
                ? "Checking whisper-cs-asr"
                : offline
                  ? "whisper-cs-asr offline"
                  : "whisper-cs-asr reachable"
            }
            className={`pill ${reachable ? "text-emerald" : "text-muted"}`}
          >
            <span className={`h-1.5 w-1.5 rounded-full ${reachable ? "bg-emerald" : "bg-slate-400"}`} aria-hidden />
            {health === null ? "Checking" : offline ? "Offline" : "Reachable"}
          </span>
        </section>
        {offline && (
          <p className="text-[13px] text-muted">
            whisper-cs-asr offline. Recording still encodes a 16 kHz WAV, and transcription waits until 127.0.0.1:8000 is up.
          </p>
        )}
        <section>
          <h2 className="text-[13px] font-semibold">Kora Glossary Prompt</h2>
          <pre className="mt-2 whitespace-pre-wrap rounded-xl border border-line bg-card px-3 py-3 text-[13px] leading-6">
            {prompt || "No glossary terms for this space yet."}
          </pre>
        </section>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="text-[12px] text-muted">
            Space
            <input
              aria-label="Voice space"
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
            Speaker profile
            <input
              aria-label="Speaker profile"
              value={speaker}
              onChange={(event) => setSpeaker(event.target.value)}
              placeholder="author"
              className="field mt-1"
            />
          </label>
          <label className="text-[12px] text-muted">
            Denoise
            <select
              aria-label="Denoise"
              value={denoise}
              onChange={(event) => setDenoise(event.target.value as DenoiseMode)}
              className="field mt-1"
            >
              <option value="none">none</option>
              <option value="spectral">spectral</option>
            </select>
          </label>
          <label className="mt-5 inline-flex items-center gap-2 text-[13px] text-ink">
            <input type="checkbox" checked={saveAsNote} onChange={(event) => setSaveAsNote(event.target.checked)} />
            Save transcript as note
          </label>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-primary" onClick={() => void toggleRecording()} disabled={busy}>
            {recording ? <Square size={14} strokeWidth={1.5} aria-hidden /> : <Mic size={14} strokeWidth={1.5} aria-hidden />}
            {recording ? "Stop recording" : "Record from Microphone"}
          </button>
          <button type="button" className="btn-quiet" onClick={() => fileRef.current?.click()} disabled={busy}>
            <Upload size={14} strokeWidth={1.5} aria-hidden />
            Upload Audio File
          </button>
          <input
            ref={fileRef}
            type="file"
            accept=".wav,.m4a,.mp3,audio/wav,audio/mpeg,audio/mp4"
            className="hidden"
            aria-label="Upload audio file"
            onChange={(event) => {
              const file = event.target.files?.[0];
              event.target.value = "";
              if (file) void transcribe(file, file.name);
            }}
          />
        </div>
        <div
          className="rounded-xl border border-dashed border-line px-4 py-6 text-center text-[13px] text-muted"
          onDragOver={(event) => event.preventDefault()}
          onDrop={(event) => {
            event.preventDefault();
            const file = event.dataTransfer.files[0];
            if (file) void transcribe(file, file.name);
          }}
        >
          Drop a .wav, .m4a, or .mp3 file
        </div>
        {error && (
          <p role="alert" className="text-[13px] text-amber">
            {error}
          </p>
        )}
        {transcript && (
          <section className="card p-4">
            <h2 className="text-[13px] font-semibold">Transcript</h2>
            <textarea
              aria-label="Transcript"
              value={transcript}
              onChange={(event) => setTranscript(event.target.value)}
              className="field mt-2 min-h-[120px]"
            />
            {savedNote && (
              <button type="button" className="mt-2 text-[13px] text-accent" onClick={() => onOpenNote(savedNote.meta.id)}>
                Open saved note
              </button>
            )}
            <div className="mt-4 rounded-xl bg-canvas px-3 py-3">
              <h3 className="text-[13px] font-semibold">Correction flywheel</h3>
              <p className="mt-1 text-[12px] leading-5 text-muted">
                Edit the transcript, then send the correction to the local ASR flywheel.
              </p>
              <button
                type="button"
                className="btn-primary mt-3"
                disabled={busy || transcript.trim() === original.trim()}
                onClick={() => void sendCorrection()}
              >
                Send Correction to ASR Flywheel
              </button>
              {notice && (
                <p role="status" className="mt-2 text-[12px] text-emerald">
                  {notice}
                </p>
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

function stopRecorder(recorder: Recorder | null) {
  if (!recorder) return;
  recorder.processor.onaudioprocess = null;
  recorder.source.disconnect();
  recorder.processor.disconnect();
  recorder.gain.disconnect();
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
