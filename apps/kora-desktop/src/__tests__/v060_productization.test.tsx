import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import type { KoraClient } from "../api/client";
import {
  connectAgentClient,
  getDesktopInfo,
  isTauriRuntime,
  listAgentClients,
  registerKoraInUserPath,
} from "../api/desktop";
import type {
  AgentClientInfo,
  AgentConnectResult,
  GraphNode,
  GraphSnapshot,
  HealthResponse,
  MemoryRecord,
  PathRegisterResult,
} from "../api/types";
import { I18nProvider, ONBOARDING_KEY } from "../i18n";
import { GraphView } from "../views/GraphView";
import { MemoriesView } from "../views/MemoriesView";
import { SettingsView } from "../views/SettingsView";

const { invoke } = vi.hoisted(() => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: Record<string, unknown>) => invoke(command, args),
}));

vi.mock("../api/desktop", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/desktop")>();
  return {
    ...actual,
    isTauriRuntime: vi.fn(() => false),
    listAgentClients: vi.fn(),
    connectAgentClient: vi.fn((clientId: string) => actual.connectAgentClient(clientId)),
    disconnectAgentClient: vi.fn(),
    registerKoraInUserPath: vi.fn(),
    getDesktopInfo: vi.fn(),
    discoverVoiceEngine: vi.fn(),
    getVoiceEngineStatus: vi.fn(),
    pickFolder: vi.fn(),
    startVoiceEngine: vi.fn(),
    stopVoiceEngine: vi.fn(),
  };
});

beforeEach(() => {
  invoke.mockReset();
  localStorage.setItem(ONBOARDING_KEY, "1");
  localStorage.setItem("kora-locale", "en");
  vi.mocked(isTauriRuntime).mockReturnValue(false);
  vi.mocked(listAgentClients).mockResolvedValue([]);
  vi.mocked(registerKoraInUserPath).mockReset();
  vi.mocked(getDesktopInfo).mockResolvedValue({
    api_base_url: "http://127.0.0.1:7788",
    kora_home: "D:\\kora_data",
    mcp_exe_path: "C:\\Kora\\kora-mcp.exe",
    version: "0.6.0",
  });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.classList.remove("dark");
  document.documentElement.style.removeProperty("--color-accent");
  delete document.documentElement.dataset.accent;
  delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Kora v0.6.0 Slice 2 productization", () => {
  it("auto-refreshes App when state_fingerprint changes on window focus", async () => {
    const vault = {
      fingerprint: "fp-idle",
      noteCount: 2,
      inboxCount: 1,
      memoryCount: 4,
    };
    installAppFetch(vault);
    render(<App />);

    expect(await screen.findByRole("button", { name: /memory inbox, 1 pending/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /all notes, 2/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /memories, 4/i })).toBeInTheDocument();

    vault.fingerprint = "fp-external-mcp";
    vault.noteCount = 5;
    vault.inboxCount = 3;
    vault.memoryCount = 7;
    window.dispatchEvent(new Event("focus"));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /memory inbox, 3 pending/i })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: /all notes, 5/i })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: /memories, 7/i })).toBeInTheDocument();
    });
  });

  it('renders Recalled 2× / 已召回 2 次 on MemoryCard', async () => {
    const client = createMemoryClient();
    const { unmount } = renderMemories(client);
    expect(await screen.findByText("Recalled 2×")).toBeInTheDocument();
    expect(screen.getByText("95%")).toBeInTheDocument();
    unmount();

    localStorage.setItem("kora-locale", "zh-CN");
    renderMemories(client);
    expect(await screen.findByText("已召回 2 次")).toBeInTheDocument();
    expect(screen.getByText("95%")).toBeInTheDocument();
  });

  it("renders detected MCP clients, connects Cursor with clientId, and registers PATH", async () => {
    vi.mocked(isTauriRuntime).mockReturnValue(true);
    (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    vi.mocked(listAgentClients).mockResolvedValue(sampleClients());
    const connected: AgentConnectResult = {
      client: {
        ...sampleClients()[0]!,
        status: "connected",
        command_in_use: "kora-mcp",
        has_space_warning: false,
      },
      backup_path: "C:\\Users\\LEE\\.cursor\\mcp.json.kora.bak",
      command_written: "kora-mcp",
    };
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "connect_agent_client") {
        expect(args).toEqual({ clientId: "cursor" });
        return connected;
      }
      throw new Error(`unmocked invoke ${command}`);
    });
    const pathResult: PathRegisterResult = {
      added: true,
      already_present: false,
      directory: "C:\\Kora",
      message: "Added C:\\Kora to the User PATH",
    };
    vi.mocked(registerKoraInUserPath).mockResolvedValue(pathResult);

    const user = userEvent.setup({ delay: null });
    render(
      <I18nProvider theme="light">
        <SettingsView
          client={createSettingsClient() as unknown as KoraClient}
          health={settingsHealth()}
          desktopInfo={{
            api_base_url: "http://127.0.0.1:7788",
            kora_home: "D:\\kora_data",
            mcp_exe_path: "C:\\Kora\\kora-mcp.exe",
            version: "0.6.0",
          }}
          theme="light"
          onThemeChange={vi.fn()}
          onReopenOnboarding={vi.fn()}
          onChanged={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(await screen.findByRole("heading", { name: "Cross-Agent MCP Integration" })).toBeInTheDocument();
    expect(await screen.findByRole("article", { name: "Cursor" })).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "Claude Desktop" })).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "Claude Code" })).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "Windsurf" })).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "Antigravity" })).toBeInTheDocument();
    expect(screen.getAllByText("Detected").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Connected").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Not Found").length).toBeGreaterThan(0);
    expect(
      screen.getByText(/Path has spaces — register global PATH then reconnect/i),
    ).toBeInTheDocument();

    const cursorRow = screen.getByRole("article", { name: "Cursor" });
    await user.click(within(cursorRow).getByRole("button", { name: "Connect" }));

    expect(connectAgentClient).toHaveBeenCalledWith("cursor");
    expect(invoke).toHaveBeenCalledWith("connect_agent_client", { clientId: "cursor" });
    expect(await screen.findByText(/\.kora\.bak/i)).toBeInTheDocument();
    expect(within(cursorRow).getByText("Connected")).toBeInTheDocument();
    expect(within(cursorRow).getByRole("button", { name: "Disconnect" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Register Global kora-mcp (PATH)" }));
    expect(registerKoraInUserPath).toHaveBeenCalledTimes(1);
    expect(await screen.findByText(/Added C:\\Kora to the User PATH/i)).toBeInTheDocument();
  });

  it("shows the all-spaces truncation hint when All spaces hits maxNodes across multiple spaces", async () => {
    const client = {
      getGraph: vi.fn().mockResolvedValue(truncatedSnapshot(60)),
      getGraphNeighbors: vi.fn(),
      rebuildGraph: vi.fn(),
    };
    render(
      <I18nProvider theme="light">
        <GraphView
          client={client as unknown as KoraClient}
          space={null}
          spaces={[
            { space: "general", note_count: 12 },
            { space: "uav-mec-rl", note_count: 8 },
          ]}
          revision={0}
          onSpaceChange={vi.fn()}
          onOpenNote={vi.fn()}
          onOpenMemory={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(
      await screen.findByText(
        /Showing top 60 nodes across all spaces — select a Space above to inspect a single domain in full/i,
      ),
    ).toBeInTheDocument();
  });
});

function installAppFetch(vault: {
  fingerprint: string;
  noteCount: number;
  inboxCount: number;
  memoryCount: number;
}) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const raw = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(raw, "http://127.0.0.1:7788").pathname;
      if (path === "/health") {
        return json({
          kora_home: "D:\\kora_data",
          note_count: vault.noteCount,
          active_memory_count: vault.memoryCount,
          inbox_count: vault.inboxCount,
          entity_count: 6,
          edge_count: 4,
          spaces: [{ space: "general", note_count: vault.noteCount }],
          embedder_model: "bge-small-zh-v1.5-onnx",
          asr_server_url: "http://127.0.0.1:8000",
          version: "0.6.0",
          state_fingerprint: vault.fingerprint,
        } satisfies HealthResponse);
      }
      if (path === "/v1/briefing") {
        return json({
          markdown: "# Briefing",
          token_estimate: 42,
          pinned_count: 1,
          active_included: 2,
          inbox_pending: vault.inboxCount,
        });
      }
      if (path === "/v1/spaces") return json([{ space: "general", note_count: vault.noteCount }]);
      if (path === "/v1/asr/health") {
        return json({ reachable: false, asr_server_url: "http://127.0.0.1:8000", upstream: null });
      }
      if (path === "/v1/notes") return json([]);
      if (path === "/v1/glossary") {
        return json({ terms: [], entries: [], prompt: "", token_estimate: 0 });
      }
      return json({ error: `unmocked ${path}`, code: "not_found" }, 404);
    }),
  );
}

function renderMemories(client: ReturnType<typeof createMemoryClient>) {
  return render(
    <I18nProvider theme="light">
      <MemoriesView
        client={client as unknown as KoraClient}
        space={null}
        spaces={[{ space: "general", note_count: 1 }]}
        revision={0}
        focusMemoryId={null}
        onSpaceChange={vi.fn()}
        onChanged={vi.fn()}
      />
    </I18nProvider>,
  );
}

function createMemoryClient() {
  return {
    getBriefing: vi.fn().mockResolvedValue({
      markdown: "# Briefing",
      token_estimate: 12,
      pinned_count: 0,
      active_included: 1,
      inbox_pending: 0,
    }),
    listMemories: vi.fn().mockResolvedValue([recalledMemory()]),
    createMemory: vi.fn(),
    setPin: vi.fn(),
    supersedeMemory: vi.fn(),
    deleteMemory: vi.fn(),
  };
}

function recalledMemory(): MemoryRecord {
  return {
    id: "mem-recall",
    text: "Prefer local embeddings for UAV MEC.",
    kind: "principle",
    space: "general",
    status: "active",
    pinned: false,
    importance: 0.9,
    decay_half_life_days: 90,
    access_count: 2,
    last_accessed_at: "2026-12-16T00:00:00Z",
    source_agent: "cursor",
    source_doc_ids: [],
    superseded_by: null,
    search_tokens: "uav mec",
    created_at: "2026-12-16T00:00:00Z",
    updated_at: "2026-12-16T00:00:00Z",
    effective_strength: 0.95,
  };
}

function createSettingsClient() {
  return {
    getAsrConfig: vi.fn().mockResolvedValue({
      asr_server_url: "http://127.0.0.1:8000",
      asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream",
    }),
    updateAsrConfig: vi.fn(),
    getAsrHealth: vi.fn(),
    rebuildGraph: vi.fn(),
    reindexEmbeddings: vi.fn(),
  };
}

function settingsHealth(): HealthResponse {
  return {
    kora_home: "D:\\kora_data",
    note_count: 2,
    active_memory_count: 4,
    inbox_count: 1,
    entity_count: 6,
    edge_count: 4,
    spaces: [{ space: "general", note_count: 2 }],
    embedder_model: "bge-small-zh-v1.5-onnx",
    asr_server_url: "http://127.0.0.1:8000",
    version: "0.6.0",
    state_fingerprint: "fp-settings",
  };
}

function sampleClients(): AgentClientInfo[] {
  return [
    {
      id: "cursor",
      name: "Cursor",
      config_path: "C:\\Users\\LEE\\.cursor\\mcp.json",
      status: "available",
      command_in_use: null,
      has_space_warning: true,
    },
    {
      id: "claude_desktop",
      name: "Claude Desktop",
      config_path: "C:\\Users\\LEE\\AppData\\Roaming\\Claude\\claude_desktop_config.json",
      status: "connected",
      command_in_use: "kora-mcp",
      has_space_warning: false,
    },
    {
      id: "claude_code",
      name: "Claude Code",
      config_path: "C:\\Users\\LEE\\.claude.json",
      status: "available",
      command_in_use: null,
      has_space_warning: false,
    },
    {
      id: "windsurf",
      name: "Windsurf",
      config_path: "C:\\Users\\LEE\\.codeium\\windsurf\\mcp_config.json",
      status: "not_found",
      command_in_use: null,
      has_space_warning: false,
    },
    {
      id: "antigravity",
      name: "Antigravity",
      config_path: "C:\\Users\\LEE\\.gemini\\antigravity\\mcp_config.json",
      status: "not_found",
      command_in_use: null,
      has_space_warning: false,
    },
  ];
}

function truncatedSnapshot(count: number): GraphSnapshot {
  const nodes: GraphNode[] = Array.from({ length: count }, (_, index) => ({
    id: `n${index}`,
    name: `entity-${index}`,
    kind: index % 2 === 0 ? "term" : "cjk",
    space: index < count / 2 ? "general" : "uav-mec-rl",
    mention_count: 2,
    doc_ids: [],
    memory_ids: [],
  }));
  return { nodes, edges: [] };
}

function json(payload: unknown, status = 200): Response {
  return new Response(JSON.stringify(payload), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}
