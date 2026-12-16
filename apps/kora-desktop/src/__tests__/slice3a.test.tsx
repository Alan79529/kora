import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import { KoraClient } from "../api/client";
import {
  discoverVoiceEngine,
  getDesktopInfo,
  getVoiceEngineStatus,
  isTauriRuntime,
  pickFolder,
} from "../api/desktop";
import { ONBOARDING_KEY } from "../i18n";

const writeText = vi.fn().mockResolvedValue(undefined);

beforeEach(() => {
  writeText.mockReset();
  writeText.mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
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

describe("desktop Tauri bridge outside Tauri", () => {
  it("returns null helpers and isTauriRuntime is false", async () => {
    expect(isTauriRuntime()).toBe(false);
    expect(await getDesktopInfo()).toBeNull();
    expect(await pickFolder()).toBeNull();
    expect(await discoverVoiceEngine()).toBeNull();
    expect(await getVoiceEngineStatus()).toBeNull();
  });
});

describe("KoraClient slice 3A", () => {
  it("joins graph kinds and passes include_notes and min_mentions", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      expect(url).toContain("/v1/graph");
      expect(url).toContain("include_notes=true");
      expect(url).toContain("min_mentions=2");
      expect(url).toMatch(/kinds=term(%2C|,)tag/);
      return json({ nodes: [], edges: [] });
    });
    vi.stubGlobal("fetch", fetchMock);
    const client = new KoraClient("http://127.0.0.1:7788");
    await client.getGraph({ include_notes: true, min_mentions: 2, kinds: ["term", "tag"] });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("reads and updates ASR config and rebuilds the graph", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.endsWith("/v1/asr/config") && method === "GET") {
        return json({ asr_server_url: "http://127.0.0.1:8000", asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" });
      }
      if (url.endsWith("/v1/asr/config") && method === "PUT") {
        expect(init?.body).toBe(JSON.stringify({ asr_server_url: "http://127.0.0.1:18000" }));
        return json({
          asr_server_url: "http://127.0.0.1:18000",
          asr_ws_url: "ws://127.0.0.1:18000/v1/audio/stream",
        });
      }
      if (url.endsWith("/v1/graph/rebuild") && method === "POST") {
        return json({ notes_indexed: 12, memories_indexed: 4, entity_count: 9, edge_count: 7 });
      }
      return json({ error: "unmocked" }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);
    const client = new KoraClient("http://127.0.0.1:7788");
    await expect(client.getAsrConfig()).resolves.toMatchObject({ asr_server_url: "http://127.0.0.1:8000" });
    await expect(client.updateAsrConfig("http://127.0.0.1:18000")).resolves.toMatchObject({
      asr_server_url: "http://127.0.0.1:18000",
    });
    await expect(client.rebuildGraph()).resolves.toEqual({
      notes_indexed: 12,
      memories_indexed: 4,
      entity_count: 9,
      edge_count: 7,
    });
  });
});

describe("onboarding, i18n, and settings", () => {
  it("shows the 3-step welcome guide and Skip marks it done", async () => {
    localStorage.setItem("kora-locale", "en");
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    expect(await screen.findByRole("dialog", { name: /welcome to kora/i })).toBeInTheDocument();
    expect(screen.getByText(/look & language/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByText(/how kora works/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByText(/quick start/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Skip" }));

    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /welcome to kora/i })).not.toBeInTheDocument();
    });
    expect(localStorage.getItem(ONBOARDING_KEY)).toBe("1");
  });

  it("switches to Simplified Chinese from Settings and applies an accent", async () => {
    localStorage.setItem(ONBOARDING_KEY, "1");
    localStorage.setItem("kora-locale", "en");
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Settings" }));
    expect(await screen.findByRole("heading", { name: "Appearance & Language" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Voice Engine (Ollama-Style)" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Cross-Agent MCP Integration" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Vault & Graph Maintenance" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Re-open Welcome Guide" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy MCP JSON" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Rebuild Clean Graph" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Emerald" }));
    expect(document.documentElement.style.getPropertyValue("--color-accent")).toBe("#059669");
    expect(localStorage.getItem("kora-accent")).toBe("emerald");

    await user.click(screen.getByRole("button", { name: "简体中文" }));
    expect(await screen.findByRole("button", { name: "设置" })).toBeInTheDocument();
    expect(localStorage.getItem("kora-locale")).toBe("zh-CN");
  });

  it("rebuilds the graph from Settings and reopens the welcome guide", async () => {
    localStorage.setItem(ONBOARDING_KEY, "1");
    localStorage.setItem("kora-locale", "en");
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Settings" }));
    await user.click(await screen.findByRole("button", { name: "Rebuild Clean Graph" }));
    expect(await screen.findByText(/Rebuilt 12 notes, 4 memories, 9 entities, 7 edges/i)).toBeInTheDocument();
    expect(calls.some((call) => call.method === "POST" && call.url.includes("/v1/graph/rebuild"))).toBe(true);

    await user.click(screen.getByRole("button", { name: "Re-open Welcome Guide" }));
    expect(await screen.findByRole("dialog", { name: /welcome to kora/i })).toBeInTheDocument();
  });
});

interface FetchCall {
  url: string;
  method: string;
  body: unknown;
}

function installFetch(): FetchCall[] {
  const calls: FetchCall[] = [];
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
          note_count: 12,
          active_memory_count: 4,
          inbox_count: 7,
          entity_count: 6,
          edge_count: 4,
          spaces: [{ space: "general", note_count: 1 }],
          embedder_model: "local-bilingual-384",
          asr_server_url: "http://127.0.0.1:8000",
          version: "0.4.0",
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
      if (path === "/v1/spaces") return json([{ space: "general", note_count: 1 }]);
      if (path === "/v1/asr/health") {
        return json({ reachable: false, asr_server_url: "http://127.0.0.1:8000", upstream: null });
      }
      if (path === "/v1/asr/config" && method === "GET") {
        return json({ asr_server_url: "http://127.0.0.1:8000", asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" });
      }
      if (path === "/v1/asr/config" && method === "PUT") {
        const record = typeof body === "object" && body !== null ? (body as Record<string, unknown>) : {};
        const asr_server_url = typeof record.asr_server_url === "string" ? record.asr_server_url : "";
        return json({ asr_server_url, asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" });
      }
      if (path === "/v1/graph/rebuild" && method === "POST") {
        return json({ notes_indexed: 12, memories_indexed: 4, entity_count: 9, edge_count: 7 });
      }
      if (path === "/v1/notes" && method === "GET") return json([]);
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
