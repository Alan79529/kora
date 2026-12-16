import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import { getDesktopInfo, pickFolder } from "../api/desktop";
import { ONBOARDING_KEY } from "../i18n";

vi.mock("../api/desktop", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/desktop")>();
  return {
    ...actual,
    pickFolder: vi.fn(),
    getDesktopInfo: vi.fn(),
  };
});

const writeText = vi.fn().mockResolvedValue(undefined);

beforeEach(() => {
  writeText.mockReset();
  writeText.mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  vi.mocked(pickFolder).mockReset();
  vi.mocked(pickFolder).mockResolvedValue(null);
  vi.mocked(getDesktopInfo).mockReset();
  vi.mocked(getDesktopInfo).mockResolvedValue({
    api_base_url: "http://127.0.0.1:7788",
    kora_home: "D:\\kora_data",
    mcp_exe_path: "C:\\Kora\\kora-mcp.exe",
    version: "0.4.0",
  });
  localStorage.setItem("kora-locale", "en");
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.classList.remove("dark");
  document.documentElement.style.removeProperty("--color-accent");
  delete document.documentElement.dataset.accent;
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Kora v0.4.0 UX", () => {
  it("opens onboarding on a fresh launch, switches locale live, picks an accent, and Finish marks it done", async () => {
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    const dialog = await screen.findByRole("dialog", { name: /welcome to kora/i });
    expect(dialog).toBeInTheDocument();
    expect(screen.getByText(/look & language/i)).toBeInTheDocument();
    expect(localStorage.getItem(ONBOARDING_KEY)).not.toBe("1");

    await user.click(within(dialog).getByRole("button", { name: "简体中文" }));
    expect(await screen.findByText("语言与外观")).toBeInTheDocument();
    expect(screen.getByText("欢迎使用 Kora")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "下一步" })).toBeInTheDocument();
    expect(localStorage.getItem("kora-locale")).toBe("zh-CN");

    await user.click(screen.getByRole("button", { name: "翠绿" }));
    expect(document.documentElement.style.getPropertyValue("--color-accent")).toBe("#059669");
    expect(localStorage.getItem("kora-accent")).toBe("emerald");

    await user.click(screen.getByRole("button", { name: "下一步" }));
    expect(screen.getByText("Kora 如何工作")).toBeInTheDocument();
    expect(screen.getByText("标准 MCP 协议与记忆收件箱")).toBeInTheDocument();
    expect(screen.queryByText(/Cursor MCP/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "下一步" }));
    expect(screen.getByText("快速开始")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "完成" }));

    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /欢迎使用 Kora/ })).not.toBeInTheDocument();
    });
    expect(localStorage.getItem(ONBOARDING_KEY)).toBe("1");
  });

  it("describes cross-agent MCP in onboarding step 2 without hardcoding Cursor MCP", async () => {
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    const dialog = await screen.findByRole("dialog", { name: /welcome to kora/i });
    await user.click(within(dialog).getByRole("button", { name: "Next" }));

    expect(screen.getByText("How Kora works")).toBeInTheDocument();
    expect(screen.getByText("Notes & Graph")).toBeInTheDocument();
    expect(screen.getByText("Standard MCP & Memory Inbox")).toBeInTheDocument();
    expect(screen.queryByText(/Cursor MCP/i)).not.toBeInTheDocument();
    expect(
      screen.getByText(/any MCP-compatible agent client \(Cursor, Claude, Windsurf, Cline, Antigravity/i),
    ).toBeInTheDocument();
    expect(screen.getByText(/never stores cloud LLM API keys/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy MCP JSON" })).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Back" }));
    await user.click(within(dialog).getByRole("button", { name: "简体中文" }));
    await user.click(within(dialog).getByRole("button", { name: "下一步" }));
    expect(screen.getByText("标准 MCP 协议与记忆收件箱")).toBeInTheDocument();
    expect(screen.getByText("笔记与图谱")).toBeInTheDocument();
    expect(screen.queryByText(/Cursor MCP/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "复制通用 MCP 配置" })).toBeInTheDocument();
    expect(screen.getByText(/任意支持 MCP 的智能体客户端/)).toBeInTheDocument();
  });

  it("updates External ASR URL, rebuilds the graph, and re-opens onboarding from Settings", async () => {
    localStorage.setItem(ONBOARDING_KEY, "1");
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Settings" }));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "External / Remote / Docker URL" }));
    const urlInput = screen.getByLabelText("ASR server URL");
    await user.clear(urlInput);
    await user.type(urlInput, "http://127.0.0.1:18000");
    await user.click(screen.getByRole("button", { name: "Save & Test Connection" }));

    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url.includes("/v1/asr/config"));
      expect(put?.body).toMatchObject({ asr_server_url: "http://127.0.0.1:18000" });
    });

    await user.click(screen.getByRole("button", { name: "Rebuild Clean Graph" }));
    expect(await screen.findByText(/Rebuilt 12 notes, 4 memories, 9 entities, 7 edges/i)).toBeInTheDocument();
    expect(calls.some((call) => call.method === "POST" && call.url.includes("/v1/graph/rebuild"))).toBe(true);

    await user.click(screen.getByRole("button", { name: "Re-open Welcome Guide" }));
    expect(await screen.findByRole("dialog", { name: /welcome to kora/i })).toBeInTheDocument();
  });

  it("fills the Import Folder path from the native Browse picker before importing", async () => {
    localStorage.setItem(ONBOARDING_KEY, "1");
    vi.mocked(pickFolder).mockResolvedValue("D:\\Notes\\PickedVault");
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Import Folder" }));
    const dialog = await screen.findByRole("dialog", { name: "Import Folder" });
    expect(
      within(dialog).getByText(
        /Import finishes immediately with full-text search & graph; 512-d offline neural embeddings run silently in the background./,
      ),
    ).toBeInTheDocument();
    const pathInput = within(dialog).getByLabelText("Folder path");
    expect(pathInput).toHaveValue("");

    await user.click(within(dialog).getByRole("button", { name: "Browse Folder…" }));
    await waitFor(() => expect(pathInput).toHaveValue("D:\\Notes\\PickedVault"));
    expect(pickFolder).toHaveBeenCalledWith({
      title: "Browse Folder…",
      defaultPath: undefined,
    });

    await user.click(within(dialog).getByRole("button", { name: "Import" }));
    await waitFor(() => {
      const imported = calls.find((call) => call.method === "POST" && call.url.includes("/v1/notes/import-folder"));
      expect(imported?.body).toMatchObject({ path: "D:\\Notes\\PickedVault" });
    });
    expect(await screen.findByTestId("imported")).toHaveTextContent("4");
    expect(await screen.findByText("Imported MAPPO note")).toBeInTheDocument();
    expect(await screen.findByTestId("indexing-banner")).toHaveTextContent("3 / 12");
  });
});

interface FetchCall {
  url: string;
  method: string;
  body: unknown;
}

function installFetch(): FetchCall[] {
  const calls: FetchCall[] = [];
  let folderImported = false;
  const importedNote = {
    id: "note-a",
    title: "Imported MAPPO note",
    space: "general",
    kind: "markdown",
    rel_path: "notes/note-a.md",
    tags: [] as string[],
    source: "import",
    content_hash: "hash-a",
    char_count: 24,
    created_at: "2026-12-16T00:00:00Z",
    updated_at: "2026-12-16T00:00:00Z",
  };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const raw = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const url = new URL(raw, "http://127.0.0.1:7788");
      const method = (init?.method ?? "GET").toUpperCase();
      let body: unknown = null;
      if (typeof init?.body === "string" && init.body) body = JSON.parse(init.body) as unknown;
      calls.push({ url: `${url.pathname}${url.search}`, method, body });
      const path = url.pathname;

      if (path === "/health") {
        return json({
          kora_home: "D:\\kora_data",
          note_count: folderImported ? 4 : 2,
          active_memory_count: 4,
          inbox_count: 7,
          entity_count: 6,
          edge_count: 4,
          spaces: [{ space: "general", note_count: folderImported ? 4 : 1 }],
          embedder_model: folderImported ? "bge-small-zh-v1.5-onnx" : "local-bilingual-384",
          asr_server_url: "http://127.0.0.1:8000",
          version: "0.5.2",
          indexing: folderImported
            ? { active: true, completed: 3, total: 12, embedder_model: "bge-small-zh-v1.5-onnx" }
            : { active: false, completed: 0, total: 0, embedder_model: "local-bilingual-384" },
        });
      }
      if (path === "/v1/briefing") {
        return json({
          markdown: "# Briefing",
          token_estimate: 42,
          pinned_count: 1,
          active_included: 2,
          inbox_pending: 3,
        });
      }
      if (path === "/v1/spaces") {
        return json([{ space: "general", note_count: folderImported ? 4 : 1 }]);
      }
      if (path === "/v1/asr/health") {
        return json({ reachable: false, asr_server_url: "http://127.0.0.1:8000", upstream: null });
      }
      if (path === "/v1/asr/config" && method === "GET") {
        return json({ asr_server_url: "http://127.0.0.1:8000", asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" });
      }
      if (path === "/v1/asr/config" && method === "PUT") {
        const record = typeof body === "object" && body !== null ? (body as Record<string, unknown>) : {};
        const asr_server_url = typeof record.asr_server_url === "string" ? record.asr_server_url : "";
        return json({ asr_server_url, asr_ws_url: "ws://127.0.0.1:18000/v1/audio/stream" });
      }
      if (path === "/v1/graph/rebuild" && method === "POST") {
        return json({ notes_indexed: 12, memories_indexed: 4, entity_count: 9, edge_count: 7 });
      }
      if (path === "/v1/notes" && method === "GET") {
        return json(folderImported ? [importedNote] : []);
      }
      if (path === "/v1/notes/note-a" && method === "GET") {
        return json({ meta: importedNote, body: "Imported MAPPO body", wikilinks: [] });
      }
      if (path === "/v1/notes/import-folder" && method === "POST") {
        folderImported = true;
        return json({
          imported: 4,
          skipped_unchanged: 2,
          failed: 1,
          doc_ids: ["note-a", "note-b", "note-c", "note-d"],
          errors: [],
        });
      }
      if (path === "/v1/glossary") {
        return json({ terms: [], entries: [], prompt: "", token_estimate: 0 });
      }
      return json({ error: `unmocked ${method} ${path}`, code: "not_found" }, 404);
    }),
  );
  return calls;
}

function json(payload: unknown, status = 200): Response {
  return new Response(JSON.stringify(payload), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}
