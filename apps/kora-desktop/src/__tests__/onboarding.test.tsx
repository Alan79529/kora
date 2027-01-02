import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { KoraClient } from "../api/client";
import type { AgentClientInfo } from "../api/types";
import { OnboardingModal } from "../components/OnboardingModal";
import { I18nProvider, LOCALE_KEY } from "../i18n";

const mockDesktop = vi.hoisted(() => ({
  listAgentClients: vi.fn<() => Promise<AgentClientInfo[]>>(),
  connectAgentClient: vi.fn(),
  getDesktopInfo: vi.fn(),
  discoverVoiceEngine: vi.fn(),
  pickFolder: vi.fn(),
  startVoiceEngine: vi.fn(),
}));

vi.mock("../api/desktop", async () => {
  const actual = await vi.importActual<typeof import("../api/desktop")>("../api/desktop");
  return {
    ...actual,
    listAgentClients: mockDesktop.listAgentClients,
    connectAgentClient: mockDesktop.connectAgentClient,
    getDesktopInfo: mockDesktop.getDesktopInfo,
    discoverVoiceEngine: mockDesktop.discoverVoiceEngine,
    pickFolder: mockDesktop.pickFolder,
    startVoiceEngine: mockDesktop.startVoiceEngine,
  };
});

function sampleAgents(): AgentClientInfo[] {
  return [
    {
      id: "trae",
      name: "Trae",
      config_path: "C:\\Users\\test\\.trae\\mcp.json",
      status: "not_found",
      command_in_use: null,
      has_space_warning: false,
    },
    {
      id: "codex",
      name: "Codex",
      config_path: "C:\\Users\\test\\.codex\\config.toml",
      status: "available",
      command_in_use: null,
      has_space_warning: false,
      post_connect_hint: "codex_reload",
    },
    {
      id: "cursor",
      name: "Cursor",
      config_path: "C:\\Users\\test\\.cursor\\mcp.json",
      status: "connected",
      command_in_use: "kora-mcp",
      has_space_warning: false,
    },
    {
      id: "claude_code",
      name: "Claude Code",
      config_path: "C:\\Users\\test\\.claude.json",
      status: "available",
      command_in_use: null,
      has_space_warning: false,
    },
    {
      id: "qoder",
      name: "Qoder",
      config_path: "C:\\Users\\test\\.qoder\\mcp.json",
      status: "not_found",
      command_in_use: null,
      has_space_warning: false,
    },
  ];
}

describe("OnboardingModal", () => {
  const fakeClient = {} as unknown as KoraClient;

  beforeEach(() => {
    localStorage.clear();
    localStorage.setItem(LOCALE_KEY, "zh-CN");
    mockDesktop.getDesktopInfo.mockResolvedValue({
      api_base_url: "http://127.0.0.1:41820",
      kora_home: "D:\\kora_data",
      mcp_exe_path: "kora-mcp",
      version: "4.2.0",
    });
    mockDesktop.listAgentClients.mockResolvedValue(sampleAgents());
    mockDesktop.connectAgentClient.mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("sorts AI assistants by status in a two-column grid and surfaces post-connect hints", async () => {
    mockDesktop.connectAgentClient.mockResolvedValue({
      client: {
        id: "codex",
        name: "Codex",
        config_path: "C:\\Users\\test\\.codex\\config.toml",
        status: "connected",
        command_in_use: "kora-mcp",
        has_space_warning: false,
        post_connect_hint: "codex_reload",
      },
      backup_path: null,
      command_written: "kora-mcp",
    });

    render(
      <I18nProvider theme="dark">
        <OnboardingModal client={fakeClient} onChanged={vi.fn()} onClose={vi.fn()} />
      </I18nProvider>,
    );

    fireEvent.click(screen.getByRole("tab", { name: "连接 AI 助手" }));

    const grid = await screen.findByTestId("onboarding-agent-grid");
    expect(grid.className).toContain("sm:grid-cols-2");

    const items = within(grid).getAllByRole("listitem");
    expect(items.map((el) => el.getAttribute("data-agent-status"))).toEqual([
      "connected",
      "available",
      "available",
      "not_found",
      "not_found",
    ]);
    expect(screen.getByText("已连接 1")).toBeInTheDocument();
    expect(screen.getByText("已检测到 2")).toBeInTheDocument();
    expect(screen.getByText("未安装 2")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "连接 Codex" }));

    await waitFor(() =>
      expect(mockDesktop.connectAgentClient).toHaveBeenCalledWith("codex"),
    );
    expect(await screen.findByRole("status")).toHaveTextContent("已写入 Codex 配置");
    expect(screen.getByText("已连接 2")).toBeInTheDocument();
    expect(screen.getByText("已检测到 1")).toBeInTheDocument();
  });

  it("closes on Escape and shows desktop-only fallback when no clients are returned", async () => {
    mockDesktop.listAgentClients.mockResolvedValue([]);
    const onClose = vi.fn();

    render(
      <I18nProvider theme="light">
        <OnboardingModal client={fakeClient} onChanged={vi.fn()} onClose={onClose} />
      </I18nProvider>,
    );

    fireEvent.click(screen.getByRole("tab", { name: "连接 AI 助手" }));
    expect(await screen.findByText(/一键自动连接仅在 Kora 桌面版中可用/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "复制手动配置" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
