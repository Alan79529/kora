import { describe, expect, it, vi } from "vitest";
import {
  AsrWebSocketClient,
  buildAsrWsUrl,
  downsampleToPcm16,
  encodeFlushMessage,
  INITIAL_ASR_LIVE_STATE,
  parseAsrWsMessage,
  PCM_SAMPLE_RATE,
  reduceAsrLiveState,
  resolveAsrWsUrl,
  StreamingPcm16Downsampler,
} from "../api/wsAsr";

describe("PCM16 downsampling", () => {
  it("converts 16 kHz float samples to Int16 PCM without resampling", () => {
    const input = new Float32Array([0, 0.5, -0.5, 1, -1]);
    const pcm = downsampleToPcm16(input, PCM_SAMPLE_RATE);
    expect(Array.from(pcm)).toEqual([0, 16383, -16384, 32767, -32768]);
  });

  it("averages 32 kHz samples down to 16 kHz Int16 frames", () => {
    const input = new Float32Array([1, 1, -1, -1, 0.5, 0.5]);
    const pcm = downsampleToPcm16(input, 32000);
    expect(pcm.length).toBe(3);
    expect(Array.from(pcm)).toEqual([32767, -32768, 16383]);
  });

  it("keeps leftover samples across streaming chunks", () => {
    const stream = new StreamingPcm16Downsampler(32000);
    const first = stream.push(new Float32Array([1]));
    expect(first.length).toBe(0);
    const second = stream.push(new Float32Array([1, -1, -1]));
    expect(Array.from(second)).toEqual([32767, -32768]);
  });
});

describe("LocalAgreement-2 message state machine", () => {
  it("parses ready, partial, and final frames", () => {
    expect(parseAsrWsMessage(JSON.stringify({ type: "ready" }))).toEqual({ type: "ready" });
    expect(
      parseAsrWsMessage(
        JSON.stringify({ type: "partial", committed: "你好", tentative: "世界", text: "你好世界" }),
      ),
    ).toEqual({
      type: "partial",
      committed: "你好",
      tentative: "世界",
      text: "你好世界",
    });
    expect(parseAsrWsMessage(JSON.stringify({ type: "final", text: "你好世界" }))).toEqual({
      type: "final",
      text: "你好世界",
    });
    expect(parseAsrWsMessage("not-json")).toBeNull();
  });

  it("fills partial text from committed + tentative when text is omitted", () => {
    const parsed = parseAsrWsMessage(JSON.stringify({ type: "partial", committed: "MAPPO", tentative: " offload" }));
    expect(parsed).toEqual({
      type: "partial",
      committed: "MAPPO",
      tentative: " offload",
      text: "MAPPO offload",
    });
  });

  it("commits tentative text on final and encodes flush", () => {
    let state = reduceAsrLiveState(INITIAL_ASR_LIVE_STATE, { type: "ready" });
    expect(state.phase).toBe("ready");
    state = reduceAsrLiveState(state, {
      type: "partial",
      committed: "无人机",
      tentative: "轨迹",
      text: "无人机轨迹",
    });
    expect(state).toMatchObject({
      phase: "partial",
      committed: "无人机",
      tentative: "轨迹",
      text: "无人机轨迹",
    });
    state = reduceAsrLiveState(state, { type: "final", text: "无人机轨迹规划" });
    expect(state).toEqual({
      phase: "final",
      committed: "无人机轨迹规划",
      tentative: "",
      text: "无人机轨迹规划",
      error: null,
    });
    expect(encodeFlushMessage()).toBe(JSON.stringify({ type: "flush" }));
  });
});

describe("ASR websocket URL", () => {
  it("appends language, step_sec, glossary prompt, and speaker_profile", () => {
    const url = buildAsrWsUrl("ws://127.0.0.1:8000/v1/audio/stream", {
      language: "zh",
      step_sec: 0.6,
      prompt: "MAPPO, MEC",
      speaker_profile: "author",
    });
    expect(url).toBe(
      "ws://127.0.0.1:8000/v1/audio/stream?language=zh&step_sec=0.6&prompt=MAPPO%2C%20MEC&speaker_profile=author",
    );
  });

  it("falls back to the local whisper-cs-asr stream when health omits asr_ws_url", () => {
    expect(resolveAsrWsUrl(undefined)).toBe("ws://127.0.0.1:18000/v1/audio/stream");
    expect(resolveAsrWsUrl({ asr_ws_url: "  " })).toBe("ws://127.0.0.1:18000/v1/audio/stream");
    expect(resolveAsrWsUrl({ asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" })).toBe(
      "ws://127.0.0.1:8000/v1/audio/stream",
    );
    expect(
      buildAsrWsUrl("ws://127.0.0.1:18000/v1/audio/stream", {
        language: "zh",
        hotwords: "MAPPO Multi-UAV",
      }),
    ).toContain("hotwords=MAPPO%20Multi-UAV");
  });
});

describe("AsrWebSocketClient", () => {
  it("sends Int16 PCM frames, flush, and applies inbound LocalAgreement-2 messages", () => {
    const sockets: FakeSocket[] = [];
    class BoundSocket extends FakeSocket {
      constructor(url: string) {
        super(url);
        sockets.push(this);
      }
    }
    const onState = vi.fn();
    const client = new AsrWebSocketClient(
      "ws://127.0.0.1:8000/v1/audio/stream?language=zh",
      { onState },
      BoundSocket as unknown as typeof WebSocket,
    );
    client.connect();
    const socket = sockets[0];
    expect(socket).toBeDefined();
    expect(socket?.url).toBe("ws://127.0.0.1:8000/v1/audio/stream?language=zh");
    socket?.open();
    socket?.emit(JSON.stringify({ type: "ready" }));
    socket?.emit(JSON.stringify({ type: "partial", committed: "hello", tentative: " world" }));
    client.sendPcm(new Int16Array([1, 2, 3]));
    client.flush();
    socket?.emit(JSON.stringify({ type: "final", text: "hello world" }));

    expect(socket?.sent).toHaveLength(2);
    expect(socket?.sent[0]).toBeInstanceOf(ArrayBuffer);
    expect(new Int16Array(socket?.sent[0] as ArrayBuffer)).toEqual(new Int16Array([1, 2, 3]));
    expect(socket?.sent[1]).toBe(JSON.stringify({ type: "flush" }));
    expect(client.state).toMatchObject({
      phase: "final",
      committed: "hello world",
      tentative: "",
      text: "hello world",
    });
    expect(onState).toHaveBeenCalled();
  });
});

class FakeSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readyState = FakeSocket.CONNECTING;
  binaryType: BinaryType = "arraybuffer";
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  sent: Array<string | ArrayBuffer> = [];

  constructor(readonly url: string) {}

  send(data: string | ArrayBuffer) {
    this.sent.push(data);
  }

  close() {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.(new CloseEvent("close"));
  }

  open() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.(new Event("open"));
  }

  emit(data: string) {
    this.onmessage?.(new MessageEvent("message", { data }));
  }
}
