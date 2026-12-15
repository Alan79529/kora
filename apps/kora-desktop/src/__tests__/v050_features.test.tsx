import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import { KoraClient } from "../api/client";
import type { NoteDetail, NoteRecord } from "../api/types";
import { ONBOARDING_KEY } from "../i18n";

interface FetchCall {
  url: string;
  method: string;
  body: unknown;
}

const writeText = vi.fn().mockResolvedValue(undefined);

beforeEach(() => {
  writeText.mockReset();
  writeText.mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  localStorage.setItem(ONBOARDING_KEY, "1");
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

describe("Kora v0.5.0 frontend", () => {
  it("opens the Clip URL modal, POSTs /v1/notes/clip-url, and opens the clipped note", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Clip URL" }));
    const dialog = await screen.findByRole("dialog", { name: "Clip URL" });

    const urlInput = within(dialog).getByLabelText("URL");
    const titleInput = within(dialog).getByLabelText("Title");
    const spaceInput = within(dialog).getByLabelText("Space");
    const tagsInput = within(dialog).getByLabelText("Tags");

    expect(urlInput).toHaveAttribute("placeholder", "https://...");
    expect(spaceInput).toHaveValue("general");

    await user.type(urlInput, "https://example.com/uav");
    await user.type(titleInput, "UAV Energy Paper");
    await user.clear(spaceInput);
    await user.type(spaceInput, "uav-mec-rl");
    await user.type(tagsInput, "uav, mec");
    await user.click(within(dialog).getByRole("button", { name: "Clip Page" }));

    await waitFor(() => {
      const clipped = calls.find((call) => call.method === "POST" && call.url.includes("/v1/notes/clip-url"));
      expect(clipped?.body).toMatchObject({
        url: "https://example.com/uav",
        title: "UAV Energy Paper",
        space: "uav-mec-rl",
        tags: ["uav", "mec"],
      });
    });

    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: "Clip URL" })).not.toBeInTheDocument();
    });
    expect(await screen.findByLabelText("Note title")).toHaveValue("UAV Energy Paper");
    expect((screen.getByLabelText("Note body") as HTMLTextAreaElement).value).toContain("CLIPONLYTOKEN");
  });

  it("shows the ONNX embedder badge and reindexes embeddings from Settings", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Settings" }));
    expect(await screen.findByRole("heading", { name: "Vault & Graph Maintenance" })).toBeInTheDocument();

    const badge = await screen.findByTestId("embedder-badge");
    await waitFor(() => {
      expect(badge).toHaveTextContent("bge-small-zh-v1.5-onnx");
    });
    expect(badge).toHaveTextContent("Offline Neural");
    expect(badge).toHaveClass("text-emerald");

    await user.click(screen.getByRole("button", { name: "Reindex Embeddings" }));
    expect(await screen.findByTestId("reindex-report")).toHaveTextContent("128 chunks / 7 memories (384d)");
    expect(calls.some((call) => call.method === "POST" && call.url.includes("/v1/embeddings/reindex"))).toBe(true);
  });

  it("POSTs clip-url and reindex through KoraClient", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.endsWith("/v1/notes/clip-url") && method === "POST") {
        expect(JSON.parse(String(init?.body))).toEqual({
          url: "https://example.com/paper",
          space: "general",
          tags: ["web"],
          title: "Paper",
        });
        return json({
          note: clippedNote("note-client", "Paper", "general", ["web"]),
          url: "https://example.com/paper",
          title: "Paper",
          char_count: 42,
        });
      }
      if (url.endsWith("/v1/embeddings/reindex") && method === "POST") {
        return json({
          chunks_reindexed: 3,
          memories_reindexed: 1,
          embedder_model: "bge-small-zh-v1.5-onnx",
          dim: 384,
        });
      }
      return json({ error: "unmocked" }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new KoraClient("http://127.0.0.1:7788");
    await expect(
      client.clipUrl({
        url: "https://example.com/paper",
        space: "general",
        tags: ["web"],
        title: "Paper",
      }),
    ).resolves.toMatchObject({
      url: "https://example.com/paper",
      title: "Paper",
      char_count: 42,
      note: { meta: { id: "note-client", title: "Paper" } },
    });
    await expect(client.reindexEmbeddings()).resolves.toEqual({
      chunks_reindexed: 3,
      memories_reindexed: 1,
      embedder_model: "bge-small-zh-v1.5-onnx",
      dim: 384,
    });
  });
});

function installFetch(): FetchCall[] {
  const calls: FetchCall[] = [];
  const notes = new Map<string, NoteDetail>();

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
          note_count: 2,
          active_memory_count: 4,
          inbox_count: 1,
          entity_count: 6,
          edge_count: 4,
          spaces: [{ space: "general", note_count: 1 }],
          embedder_model: "bge-small-zh-v1.5-onnx",
          asr_server_url: "http://127.0.0.1:8000",
          version: "0.5.0",
        });
      }
      if (path === "/v1/briefing") {
        return json({
          markdown: "# Briefing",
          token_estimate: 42,
          pinned_count: 1,
          active_included: 2,
          inbox_pending: 1,
        });
      }
      if (path === "/v1/spaces") return json([{ space: "general", note_count: 1 }]);
      if (path === "/v1/asr/health") {
        return json({ reachable: false, asr_server_url: "http://127.0.0.1:8000", upstream: null });
      }
      if (path === "/v1/asr/config" && method === "GET") {
        return json({ asr_server_url: "http://127.0.0.1:8000", asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream" });
      }
      if (path === "/v1/notes" && method === "GET") {
        return json([...notes.values()].map((item) => item.meta));
      }
      if (path === "/v1/notes/clip-url" && method === "POST") {
        const payload = record(body);
        const tags = Array.isArray(payload.tags)
          ? payload.tags.filter((tag): tag is string => typeof tag === "string")
          : [];
        const clipped = clippedNote(
          "note-clipped",
          stringField(payload, "title") || "Clipped page",
          stringField(payload, "space") || "general",
          tags,
        );
        notes.set(clipped.meta.id, clipped);
        return json(
          {
            note: clipped,
            url: stringField(payload, "url"),
            title: clipped.meta.title,
            char_count: clipped.meta.char_count,
          },
          201,
        );
      }
      const notePath = /^\/v1\/notes\/([^/]+)$/.exec(path);
      if (notePath?.[1] && method === "GET") {
        const found = notes.get(decodeURIComponent(notePath[1]));
        return found ? json(found) : json({ error: "not found", code: "not_found" }, 404);
      }
      if (path === "/v1/embeddings/reindex" && method === "POST") {
        return json({
          chunks_reindexed: 128,
          memories_reindexed: 7,
          embedder_model: "bge-small-zh-v1.5-onnx",
          dim: 384,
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

function clippedNote(id: string, title: string, space: string, tags: string[]): NoteDetail {
  const body = `# ${title}\n\n> Source: https://example.com/uav\n\nCLIPONLYTOKEN\n`;
  const meta: NoteRecord = {
    id,
    title,
    space,
    kind: "markdown",
    rel_path: `notes/${id}.md`,
    tags,
    source: "https://example.com/uav",
    content_hash: "clip-hash",
    char_count: body.length,
    created_at: "2026-12-15T00:00:00Z",
    updated_at: "2026-12-15T00:00:00Z",
  };
  return { meta, body, wikilinks: [] };
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};
}

function stringField(value: Record<string, unknown>, key: string): string {
  const field = value[key];
  return typeof field === "string" ? field : "";
}
