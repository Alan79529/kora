import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { KoraClient } from "../api/client";
import type {
  AsrHealth,
  HealthResponse,
  InboxItem,
  MemoryRecord,
  NoteDetail,
  NoteRecord,
} from "../api/types";
import { I18nProvider, LOCALE_KEY, ONBOARDING_KEY } from "../i18n";
import { MemoriesView } from "../views/MemoriesView";
import { NotesView } from "../views/NotesView";
import { SettingsView } from "../views/SettingsView";
import { VoiceView } from "../views/VoiceView";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function sampleHealth(overrides: Partial<HealthResponse> = {}): HealthResponse {
  return {
    kora_home: "D:\\kora_data",
    note_count: 2,
    active_memory_count: 2,
    inbox_count: 1,
    entity_count: 4,
    edge_count: 3,
    spaces: [
      { space: "general", note_count: 1 },
      { space: "uav-mec-rl", note_count: 1 },
    ],
    embedder_model: "bge-small-zh-v1.5-onnx",
    asr_server_url: "http://127.0.0.1:18000",
    asr_ws_url: "ws://127.0.0.1:18000/v1/audio/stream",
    version: "4.1.0",
    state_fingerprint: "fp-1",
    ...overrides,
  };
}

function sampleMemory(overrides: Partial<MemoryRecord> = {}): MemoryRecord {
  return {
    id: "mem-1",
    text: "Prefer Mermaid diagrams before implementing architecture changes.",
    kind: "preference",
    space: "general",
    status: "active",
    pinned: true,
    importance: 0.9,
    decay_half_life_days: 365,
    access_count: 4,
    last_accessed_at: "2026-12-26T00:00:00Z",
    source_agent: "cursor-grok-4.6",
    source_doc_ids: [],
    superseded_by: null,
    search_tokens: "",
    created_at: "2026-12-20T00:00:00Z",
    updated_at: "2026-12-26T00:00:00Z",
    effective_strength: 1,
    ...overrides,
  };
}

function sampleNote(overrides: Partial<NoteRecord> = {}): NoteRecord {
  return {
    id: "doc-1",
    title: "Multi-UAV MEC Notes",
    space: "uav-mec-rl",
    kind: "note",
    rel_path: "notes/doc-1.md",
    tags: ["MAPPO"],
    source: "human",
    content_hash: "hash-1",
    char_count: 42,
    created_at: "2026-12-25T00:00:00Z",
    updated_at: "2026-12-26T00:00:00Z",
    ...overrides,
  };
}

describe("Kora v3 Desktop Experience", () => {
  beforeEach(() => {
    localStorage.setItem(LOCALE_KEY, "zh-CN");
    localStorage.setItem(ONBOARDING_KEY, "1");
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it("renders minimal 4+2 navigation, unified Memory with zero code jargon, and re-openable Guide", async () => {
    const note = sampleNote();
    const detail: NoteDetail = {
      meta: note,
      body: "MAPPO works well in Multi-UAV MEC.",
      wikilinks: [],
      backlinks: [{ doc_id: "doc-2", title: "Reward Shaping", space: "uav-mec-rl" }],
    };
    const activeMem = sampleMemory();
    const pendingItem: InboxItem = {
      memory: sampleMemory({
        id: "mem-inbox-1",
        text: "Use 32-layer Whisper v6 Pro for technical voice notes.",
        status: "inbox",
        pinned: false,
        source_doc_ids: ["doc-1"],
      }),
      source_docs: [{ id: "doc-1", title: "Multi-UAV MEC Notes", space: "uav-mec-rl" }],
      conflict_candidates: [],
    };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/health")) return jsonResponse(sampleHealth());
      if (url.endsWith("/v1/spaces")) return jsonResponse(sampleHealth().spaces);
      if (url.includes("/v1/asr/health")) {
        return jsonResponse({
          reachable: true,
          asr_server_url: "http://127.0.0.1:18000",
          asr_ws_url: "ws://127.0.0.1:18000/v1/audio/stream",
          model: "v6-large-v3-pro",
          vram_mb: 2048,
          upstream: null,
        } satisfies AsrHealth);
      }
      if (url.includes("/v1/notes/doc-1")) return jsonResponse(detail);
      if (url.includes("/v1/notes/suggest-links")) {
        return jsonResponse({
          suggestions: [{ term: "MAPPO", target_doc_id: null, occurrences: 1 }],
        });
      }
      if (url.includes("/v1/notes")) return jsonResponse([note]);
      if (url.includes("/v1/inbox")) return jsonResponse([pendingItem]);
      if (url.includes("/v1/memories")) return jsonResponse([activeMem]);
      if (url.includes("/v1/briefing")) {
        return jsonResponse({
          markdown: "- Prefer Mermaid diagrams",
          token_estimate: 12,
          pinned_count: 1,
          active_included: 0,
          inbox_pending: 1,
        });
      }
      return jsonResponse({});
    });

    render(<App />);

    // 4 core nav items + pending badge on Memory (no separate Memory Inbox nav!)
    expect(await screen.findByTestId("inbox-badge")).toHaveTextContent("1");
    expect(screen.queryByRole("button", { name: /记忆收件箱/ })).not.toBeInTheDocument();

    // Switch to unified Memory view
    fireEvent.click(screen.getByRole("button", { name: /记忆，1 条待确认/ }));
    expect(await screen.findByTestId("pending-review-section")).toBeInTheDocument();
    expect(screen.getByText("Multi-UAV MEC Notes")).toBeInTheDocument();
    expect(screen.getAllByText("偏好习惯").length).toBeGreaterThan(0);
    expect(screen.getAllByText("默认空间").length).toBeGreaterThan(0);

    // Zero internal code jargon leaked into DOM
    const bodyText = document.body.textContent ?? "";
    expect(bodyText).not.toContain("kora_propose_memory");
    expect(bodyText).not.toContain("kora_read_note");
    expect(bodyText).not.toContain("cursor-grok-4.6");
    expect(bodyText).not.toContain("exp07_dpo_grpo");

    // Open AI Preview modal on demand (not cluttering the main screen!)
    fireEvent.click(screen.getByRole("button", { name: "预览 AI 视角" }));
    expect(await screen.findByRole("dialog", { name: "AI 助手会看到的个人摘要" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "完成" }));

    // Guide can be reopened anytime from sidebar
    fireEvent.click(screen.getByRole("button", { name: "使用引导" }));
    expect(await screen.findByRole("dialog", { name: "使用引导" })).toBeInTheDocument();
  });

  it("supports inline memory editing and conflict replacement in MemoriesView", async () => {
    const existing = sampleMemory({ id: "mem-old", text: "Old rule", pinned: false });
    const pending: InboxItem = {
      memory: sampleMemory({ id: "mem-new", text: "Updated rule", status: "inbox", pinned: false }),
      source_docs: [{ id: "doc-1", title: "Architecture Doc", space: "general" }],
      conflict_candidates: [{ memory: existing, similarity: 0.88 }],
    };
    const updateMemory = vi.fn(async () => ({ ...existing, text: "Edited rule" }));
    const approveInbox = vi.fn(async () => ({ ...pending.memory, status: "active" as const }));
    const client = {
      listInbox: vi.fn(async () => [pending]),
      listMemories: vi.fn(async () => [existing]),
      getBriefing: vi.fn(async () => ({
        markdown: "",
        token_estimate: 0,
        pinned_count: 0,
        active_included: 1,
        inbox_pending: 1,
      })),
      updateMemory,
      approveInbox,
      rejectInbox: vi.fn(),
      setPin: vi.fn(),
      supersedeMemory: vi.fn(),
      deleteMemory: vi.fn(),
      createMemory: vi.fn(),
    } as unknown as KoraClient;

    render(
      <I18nProvider theme="light">
        <MemoriesView
          client={client}
          space={null}
          revision={0}
          focusMemoryId={null}
          onOpenNote={vi.fn()}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    // Replace existing conflict from inline pending card
    fireEvent.click(await screen.findByRole("button", { name: "替换旧记忆" }));
    await waitFor(() =>
      expect(approveInbox).toHaveBeenCalledWith(
        "mem-new",
        expect.objectContaining({ supersedes_id: "mem-old" }),
      ),
    );

    // Inline edit active memory
    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    const boxes = screen.getAllByLabelText("记忆内容");
    fireEvent.change(boxes[boxes.length - 1], { target: { value: "Edited rule" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() =>
      expect(updateMemory).toHaveBeenCalledWith("mem-old", expect.objectContaining({ text: "Edited rule" })),
    );
  });

  it("applies non-destructive wikilink suggestions and syncs voice transcript edits in NotesView", async () => {
    const note = sampleNote({ source: "voice" });
    const detail: NoteDetail = {
      meta: note,
      body: "We train MAPPO policies on Multi-UAV tasks.",
      wikilinks: [],
      backlinks: [],
      voice_meta: {
        doc_id: "doc-1",
        asr_raw: "We train mapo policies on Multi-UAV tasks.",
        asr_model: "v6-large-v3-pro",
        speaker_profile: "me",
        prompt_used: "MAPPO, Multi-UAV",
        feedback_sent: false,
        created_at: "2026-12-26T00:00:00Z",
      },
    };
    const submitAsrFeedback = vi.fn(async () => ({ ok: true, upstream: {} }));
    const markVoiceFeedbackSent = vi.fn(async () => ({ feedback_sent: true, id: "doc-1" }));
    const updateNote = vi.fn(async (_id: string, body: { body: string }) => ({
      ...detail,
      body: body.body,
    }));
    const client = {
      listNotes: vi.fn(async () => [note]),
      getNote: vi.fn(async () => detail),
      suggestLinks: vi.fn(async () => [{ term: "MAPPO", target_doc_id: null, occurrences: 1 }]),
      updateNote,
      submitAsrFeedback,
      markVoiceFeedbackSent,
    } as unknown as KoraClient;

    render(
      <I18nProvider theme="light">
        <NotesView
          client={client}
          space={null}
          spaces={[{ space: "uav-mec-rl", note_count: 1 }]}
          revision={0}
          jumpNoteId={null}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    // Non-destructive wikilink suggestion chip wraps MAPPO into [[MAPPO]]
    const chip = await screen.findByRole("button", { name: "+ MAPPO" });
    fireEvent.click(chip);
    const bodyField = screen.getByLabelText("正文") as HTMLTextAreaElement;
    expect(bodyField.value).toContain("[[MAPPO]]");

    // Voice correction banner triggers feedback submission
    const syncBtn = await screen.findByRole("button", { name: "同步纠错以优化语音识别" });
    fireEvent.click(syncBtn);
    await waitFor(() =>
      expect(submitAsrFeedback).toHaveBeenCalledWith(
        expect.objectContaining({
          asr_raw: "We train mapo policies on Multi-UAV tasks.",
          doc_id: "doc-1",
        }),
      ),
    );
  });

  it("shows shared voice status, speaker filter auto-spectral, and speaker diagnostics in VoiceView", async () => {
    const transcribeAudio = vi.fn(async () => ({
      transcript: "MAPPO 收敛速度很快",
      glossary_used: "MAPPO",
      hotwords_used: "MAPPO",
      asr_model: "v6-large-v3-pro",
      speaker_diagnostics: { kept: 5, rejected: 2, mean_similarity: 0.84 },
      saved_note: null,
      upstream: {},
    }));
    const client = {
      getAsrHealth: vi.fn(async () => ({
        reachable: true,
        asr_server_url: "http://127.0.0.1:18000",
        asr_ws_url: "ws://127.0.0.1:18000/v1/audio/stream",
        model: "v6-large-v3-pro",
        vram_mb: 2048,
        upstream: {},
      })),
      getGlossary: vi.fn(async () => ({
        terms: ["MAPPO", "Multi-UAV"],
        entries: [],
        prompt: "MAPPO, Multi-UAV",
        hotwords: "MAPPO Multi-UAV",
        token_estimate: 8,
      })),
      listSpeakers: vi.fn(async () => [{ name: "本人" }]),
      transcribeAudio,
    } as unknown as KoraClient;

    render(
      <I18nProvider theme="light">
        <VoiceView
          client={client}
          space="uav-mec-rl"
          spaces={[{ space: "uav-mec-rl", note_count: 1 }]}
          onOpenNote={vi.fn()}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(await screen.findByText(/2\.0 GB/)).toBeInTheDocument();
    expect(screen.getByText("已自动加载 2 个当前领域热词")).toBeInTheDocument();

    // Picking a speaker profile automatically upgrades denoise to spectral
    const speakerSelect = screen.getByLabelText("声纹过滤") as HTMLSelectElement;
    fireEvent.change(speakerSelect, { target: { value: "本人" } });
    const denoiseSelect = screen.getByLabelText("背景降噪") as HTMLSelectElement;
    expect(denoiseSelect.value).toBe("spectral");

    // Batch upload renders speaker diagnostics cleanly
    fireEvent.click(screen.getByRole("button", { name: "导入音频" }));
    const fileInput = screen.getByLabelText("上传音频文件");
    const file = new File(["wav"], "note.wav", { type: "audio/wav" });
    fireEvent.change(fileInput, { target: { files: [file] } });

    expect(await screen.findByText(/已保留 5 段本人语音 · 过滤 2 段旁人干扰/)).toBeInTheDocument();
    expect(transcribeAudio).toHaveBeenCalledWith(
      expect.objectContaining({
        speaker_profile: "本人",
        denoise: "spectral",
        glossary_postprocess: true,
      }),
    );
  });

  it("renders calm v4 Memory activity bar, relation pills, and Settings Kora-Gate & capture status with zero jargon", async () => {
    const pending: InboxItem = {
      memory: sampleMemory({
        id: "mem-v4-pending",
        text: "Upgrade local retrieval gate to calibrated 0.6B FP16 ONNX.",
        status: "inbox",
        pinned: false,
      }),
      source_docs: [],
      conflict_candidates: [],
    };
    const ingestStatus = {
      total_events: 8344,
      pending_dream_events: 12,
      secrets_redacted_total: 90,
      gate_active: true,
      gate_model: "kora-gate-qwen3-0.6b",
      sources: [
        { source: "antigravity", detected: true, event_count: 3100, pending_count: 5, last_event_at: null },
        { source: "cursor", detected: true, event_count: 4822, pending_count: 7, last_event_at: null },
        { source: "whisperflow", detected: true, event_count: 422, pending_count: 0, last_event_at: null },
        { source: "codex", detected: true, event_count: 274, pending_count: 4, last_event_at: null },
        { source: "claude_code", detected: true, event_count: 11, pending_count: 2, last_event_at: null },
        { source: "workbuddy", detected: true, event_count: 9, pending_count: 1, last_event_at: null },
      ],
    };
    const syncLocalIngest = vi.fn(async () => ({
      scanned: 24,
      inserted: 6,
      skipped_duplicates: 18,
      secrets_redacted: 2,
    }));
    const client = {
      listInbox: vi.fn(async () => [pending]),
      listMemories: vi.fn(async () => []),
      getIngestStatus: vi.fn(async () => ingestStatus),
      syncLocalIngest,
      listMemoryRelations: vi.fn(async () => [
        { src_id: "mem-v4-pending", dst_id: "mem-old", view: "semantic", relation: "SUPERSEDE" },
        { src_id: "mem-v4-pending", dst_id: "mem-old-2", view: "semantic", relation: "CONTRADICT" },
      ]),
      getBriefing: vi.fn(async () => ({
        markdown: "## Core Profile & Preferences\n- 偏好先用表格对比方案。\n",
        token_estimate: 16,
        pinned_count: 1,
        active_included: 0,
        inbox_pending: 1,
      })),
      getAsrConfig: vi.fn(async () => ({ asr_server_url: "http://127.0.0.1:18000", asr_ws_url: "" })),
      exportWhisperPairs: vi.fn(async () => ({ count: 0, pairs: [] })),
      getDoctor: vi.fn(async () => ({
        overall_status: "warning" as const,
        findings: [
          {
            severity: "warning" as const,
            code: "empty_recall_inbox_only",
            title: "Active memories empty",
            detail: "2 proposals waiting in inbox",
            hint: "Approve memories in Inbox",
          },
        ],
        markdown: "# Kora Doctor Report\n- Home: ~/kora_data\n",
      })),
    } as unknown as KoraClient;

    render(
      <I18nProvider theme="light">
        <MemoriesView
          client={client}
          space={null}
          revision={0}
          focusMemoryId={null}
          onOpenNote={vi.fn()}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(await screen.findByTestId("memory-activity-bar")).toBeInTheDocument();
    expect(screen.getByText(/已收录 8344 条本地记录 · 12 条待整理/)).toBeInTheDocument();
    expect(await screen.findByTestId("relation-pill-supersede")).toHaveTextContent("替代旧记忆");
    expect(await screen.findByTestId("relation-pill-contradict")).toHaveTextContent("存在冲突");

    // Open AI Preview modal and verify zero raw Markdown (`##`) leaks onto screen
    fireEvent.click(screen.getByRole("button", { name: "预览 AI 视角" }));
    const previewList = await screen.findByTestId("briefing-preview-list");
    expect(previewList).toHaveTextContent("核心画像与偏好");
    expect(previewList).toHaveTextContent("偏好先用表格对比方案。");
    expect(previewList.textContent).not.toContain("##");
    fireEvent.click(screen.getByRole("button", { name: "完成" }));

    fireEvent.click(screen.getByRole("button", { name: "同步会话" }));
    expect(await screen.findByText(/本次新增 6 条记录，已自动隐藏 2 处密钥/)).toBeInTheDocument();
    expect(syncLocalIngest).toHaveBeenCalledTimes(1);

    cleanup();

    render(
      <I18nProvider theme="light">
        <SettingsView
          client={client}
          health={sampleHealth({ gate_model: "kora-gate-qwen3-0.6b" })}
          theme="light"
          onThemeChange={vi.fn()}
          onReopenOnboarding={vi.fn()}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(await screen.findByTestId("gate-badge")).toHaveTextContent("已就绪 · 离线守护");
    expect(screen.getByText("Antigravity")).toBeInTheDocument();
    expect(screen.getByText("Cursor")).toBeInTheDocument();
    expect(screen.getByText("WhisperFlow")).toBeInTheDocument();
    expect(screen.getByText("Codex")).toBeInTheDocument();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
    expect(screen.getByText("WorkBuddy")).toBeInTheDocument();
    expect(screen.getByText(/累计自动隐藏 90 处敏感密钥/)).toBeInTheDocument();

    // Expand manual configuration and verify Standard JSON / Codex TOML / OpenCode JSON tabs
    fireEvent.click(screen.getByRole("button", { name: "查看手动配置" }));
    const snippet = await screen.findByTestId("manual-mcp-snippet");
    expect(snippet.textContent).toContain('"mcpServers"');
    fireEvent.click(screen.getByRole("button", { name: "Codex (TOML)" }));
    expect(snippet.textContent).toContain("[mcp_servers.kora]");
    fireEvent.click(screen.getByRole("button", { name: "OpenCode" }));
    expect(snippet.textContent).toContain('"type": "local"');

    const text = document.body.textContent ?? "";
    expect(text).not.toContain("raw_events");
    expect(text).not.toContain("ingest_cursors");
    expect(text).not.toContain("MatMulNBits");

    // Copy sanitized diagnostics report
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    fireEvent.click(screen.getByTestId("copy-diagnostics-btn"));
    expect(await screen.findByText(/已复制脱敏诊断报告（发现 1 项提醒/)).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith("# Kora Doctor Report\n- Home: ~/kora_data\n");
  });
});
