export const PCM_SAMPLE_RATE = 16000;

export const DEFAULT_ASR_WS_URL = "ws://127.0.0.1:18000/v1/audio/stream";

export type AsrLivePhase = "idle" | "connecting" | "ready" | "partial" | "final" | "error";

export interface AsrLiveState {
  phase: AsrLivePhase;
  committed: string;
  tentative: string;
  text: string;
  error: string | null;
}

export const INITIAL_ASR_LIVE_STATE: AsrLiveState = {
  phase: "idle",
  committed: "",
  tentative: "",
  text: "",
  error: null,
};

export type AsrWsInbound =
  | { type: "ready" }
  | { type: "partial"; committed: string; tentative: string; text: string }
  | { type: "final"; text: string }
  | { type: "error"; message: string };

export interface AsrWsQuery {
  language?: string;
  step_sec?: number;
  prompt?: string;
  hotwords?: string;
  speaker_profile?: string;
  denoise?: string;
}

export interface AsrStreamHandlers {
  onState?: (state: AsrLiveState) => void;
  onError?: (error: Error) => void;
  onClose?: () => void;
}

type SocketCtor = {
  new (url: string): WebSocket;
  readonly OPEN: number;
};

export function floatToPcm16(samples: Float32Array): Int16Array {
  const output = new Int16Array(samples.length);
  for (let index = 0; index < samples.length; index += 1) {
    const sample = Math.max(-1, Math.min(1, samples[index] ?? 0));
    output[index] = sample < 0 ? sample * 0x8000 : sample * 0x7fff;
  }
  return output;
}

export function downsampleFloat32(
  input: Float32Array,
  inputRate: number,
  outputRate = PCM_SAMPLE_RATE,
): Float32Array {
  if (inputRate === outputRate) return input;
  const ratio = inputRate / outputRate;
  const length = Math.floor(input.length / ratio);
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

export function downsampleToPcm16(
  input: Float32Array,
  inputRate: number,
  outputRate = PCM_SAMPLE_RATE,
): Int16Array {
  return floatToPcm16(downsampleFloat32(input, inputRate, outputRate));
}

export class StreamingPcm16Downsampler {
  private pending = new Float32Array(0);

  constructor(
    private readonly inputRate: number,
    private readonly outputRate = PCM_SAMPLE_RATE,
  ) {}

  push(chunk: ArrayLike<number>): Int16Array {
    const incoming = chunk instanceof Float32Array ? chunk : Float32Array.from(chunk);
    const merged = new Float32Array(this.pending.length + incoming.length);
    merged.set(this.pending);
    merged.set(incoming, this.pending.length);
    if (this.inputRate === this.outputRate) {
      this.pending = new Float32Array(0);
      return floatToPcm16(merged);
    }
    const ratio = this.inputRate / this.outputRate;
    const outLength = Math.floor(merged.length / ratio);
    if (outLength === 0) {
      this.pending = merged;
      return new Int16Array(0);
    }
    const output = downsampleFloat32(merged, this.inputRate, this.outputRate);
    const consumed = Math.min(merged.length, Math.floor(outLength * ratio));
    this.pending = merged.slice(consumed);
    return floatToPcm16(output);
  }
}

export function encodeFlushMessage(): string {
  return JSON.stringify({ type: "flush" });
}

export function encodeEofMessage(): string {
  return JSON.stringify({ type: "eof" });
}

export function resolveAsrWsUrl(health?: { asr_ws_url?: string } | null): string {
  const url = health?.asr_ws_url?.trim();
  return url ? url : DEFAULT_ASR_WS_URL;
}

export function buildAsrWsUrl(baseUrl: string, query: AsrWsQuery = {}): string {
  const params: string[] = [];
  const push = (key: string, value: string | number | undefined) => {
    if (value === undefined || value === "") return;
    params.push(`${encodeURIComponent(key)}=${encodeURIComponent(String(value))}`);
  };
  push("language", query.language);
  if (query.step_sec !== undefined) push("step_sec", query.step_sec);
  push("prompt", query.prompt);
  push("hotwords", query.hotwords);
  push("speaker_profile", query.speaker_profile);
  if (query.denoise && query.denoise !== "none") push("denoise", query.denoise);
  if (params.length === 0) return baseUrl;
  const joiner = baseUrl.includes("?") ? "&" : "?";
  return `${baseUrl}${joiner}${params.join("&")}`;
}

export function parseAsrWsMessage(raw: string): AsrWsInbound | null {
  let value: unknown;
  try {
    value = JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
  if (!isRecord(value) || typeof value.type !== "string") return null;
  if (value.type === "ready") return { type: "ready" };
  if (value.type === "final") {
    return { type: "final", text: typeof value.text === "string" ? value.text : "" };
  }
  if (value.type === "error") {
    return {
      type: "error",
      message: typeof value.message === "string" ? value.message : "ASR stream error",
    };
  }
  if (value.type === "partial") {
    const committed = typeof value.committed === "string" ? value.committed : "";
    const tentative = typeof value.tentative === "string" ? value.tentative : "";
    const text = typeof value.text === "string" ? value.text : `${committed}${tentative}`;
    return { type: "partial", committed, tentative, text };
  }
  return null;
}

export function reduceAsrLiveState(state: AsrLiveState, event: AsrWsInbound): AsrLiveState {
  if (event.type === "ready") {
    return { ...state, phase: "ready", error: null };
  }
  if (event.type === "partial") {
    return {
      phase: "partial",
      committed: event.committed,
      tentative: event.tentative,
      text: event.text,
      error: null,
    };
  }
  if (event.type === "final") {
    return {
      phase: "final",
      committed: event.text,
      tentative: "",
      text: event.text,
      error: null,
    };
  }
  return {
    ...state,
    phase: "error",
    error: event.message,
  };
}

export class AsrWebSocketClient {
  private socket: WebSocket | null = null;
  private current: AsrLiveState = { ...INITIAL_ASR_LIVE_STATE };
  private closedByUs = false;
  private closingGracefully = false;
  private finalsSeen = 0;

  constructor(
    private readonly url: string,
    private readonly handlers: AsrStreamHandlers = {},
    private readonly SocketCtor: SocketCtor = WebSocket,
  ) {}

  get state(): AsrLiveState {
    return this.current;
  }

  get finalCount(): number {
    return this.finalsSeen;
  }

  get isOpen(): boolean {
    return Boolean(this.socket && this.socket.readyState === this.SocketCtor.OPEN);
  }

  connect(): void {
    this.teardown(false);
    this.closedByUs = false;
    this.closingGracefully = false;
    this.finalsSeen = 0;
    this.setState({ ...INITIAL_ASR_LIVE_STATE, phase: "connecting" });
    try {
      this.socket = new this.SocketCtor(this.url);
    } catch (error) {
      this.fail(error);
      return;
    }
    this.socket.binaryType = "arraybuffer";
    this.socket.onmessage = (event) => {
      if (typeof event.data !== "string") return;
      const parsed = parseAsrWsMessage(event.data);
      if (!parsed) return;
      if (parsed.type === "final") this.finalsSeen += 1;
      this.setState(reduceAsrLiveState(this.current, parsed));
      if (parsed.type === "error") {
        this.handlers.onError?.(new Error(parsed.message));
      }
    };
    this.socket.onerror = () => {
      if (this.closingGracefully || this.closedByUs) return;
      this.fail(new Error("ASR WebSocket is unreachable"));
    };
    this.socket.onclose = () => {
      this.socket = null;
      if (
        !this.closedByUs &&
        !this.closingGracefully &&
        this.current.phase !== "final" &&
        this.current.phase !== "error"
      ) {
        this.fail(new Error("ASR WebSocket is unreachable"));
      }
      this.handlers.onClose?.();
    };
  }

  sendPcm(frame: Int16Array): void {
    if (!this.socket || this.socket.readyState !== this.SocketCtor.OPEN) return;
    const copy = new Int16Array(frame.length);
    copy.set(frame);
    this.socket.send(copy.buffer);
  }

  flush(): void {
    if (!this.socket || this.socket.readyState !== this.SocketCtor.OPEN) return;
    this.socket.send(encodeFlushMessage());
  }

  eof(): void {
    this.closingGracefully = true;
    if (!this.socket || this.socket.readyState !== this.SocketCtor.OPEN) return;
    this.socket.send(encodeEofMessage());
  }

  close(): void {
    this.teardown(true);
  }

  private teardown(intentional: boolean) {
    this.closedByUs = intentional;
    if (!this.socket) return;
    this.socket.onmessage = null;
    this.socket.onerror = null;
    this.socket.onclose = null;
    try {
      this.socket.close();
    } catch {
      // Closing a already-closed socket is harmless.
    }
    this.socket = null;
  }

  private fail(error: unknown) {
    const err = error instanceof Error ? error : new Error("ASR WebSocket is unreachable");
    this.setState({
      ...this.current,
      phase: "error",
      error: err.message || "ASR WebSocket is unreachable",
    });
    this.handlers.onError?.(err);
    this.teardown(true);
  }

  private setState(next: AsrLiveState) {
    this.current = next;
    this.handlers.onState?.(next);
  }
}

export async function startMicPcm16Capture(onFrame: (pcm: Int16Array) => void): Promise<() => void> {
  const AudioCtx =
    window.AudioContext ??
    (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx || !navigator.mediaDevices?.getUserMedia) {
    throw new Error("Microphone is unavailable in this environment.");
  }
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  const context = new AudioCtx();
  const source = context.createMediaStreamSource(stream);
  const processor = context.createScriptProcessor(4096, 1, 1);
  const gain = context.createGain();
  gain.gain.value = 0;
  const downsampler = new StreamingPcm16Downsampler(context.sampleRate);
  processor.onaudioprocess = (event) => {
    const pcm = downsampler.push(new Float32Array(event.inputBuffer.getChannelData(0)));
    if (pcm.length > 0) onFrame(pcm);
  };
  source.connect(processor);
  processor.connect(gain);
  gain.connect(context.destination);
  return () => {
    processor.onaudioprocess = null;
    try {
      source.disconnect();
      processor.disconnect();
      gain.disconnect();
    } catch {
      // Nodes may already be disconnected during teardown.
    }
    for (const track of stream.getTracks()) track.stop();
    void context.close();
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}
