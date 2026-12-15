import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import type { MemoryRecord, NoteDetail, NoteRecord } from "../api/types";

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
  localStorage.setItem("kora-onboarding-done", "1");
  localStorage.setItem("kora-locale", "en");
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.classList.remove("dark");
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Kora desktop e2e", () => {
  it("creates a note, imports a folder, and shows imported / skipped_unchanged / failed", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "New Note" }));
    await waitFor(() => expect(screen.getByLabelText("Note title")).toHaveValue("Untitled"));

    await user.click(screen.getByRole("button", { name: "Import Folder" }));
    const dialog = await screen.findByRole("dialog", { name: "Import Folder" });
    await user.type(within(dialog).getByLabelText("Folder path"), "D:\\Notes\\ObsidianVault");
    await user.type(within(dialog).getByLabelText("Space override"), "uav-mec-rl");
    await user.click(within(dialog).getByRole("button", { name: "Import" }));

    expect(await screen.findByTestId("imported")).toHaveTextContent("4");
    expect(screen.getByTestId("skipped_unchanged")).toHaveTextContent("2");
    expect(screen.getByTestId("failed")).toHaveTextContent("1");
    expect(screen.getByText("imported")).toBeInTheDocument();
    expect(screen.getByText("skipped_unchanged")).toBeInTheDocument();
    expect(screen.getByText("failed")).toBeInTheDocument();

    await waitFor(() => {
      const imported = calls.find((call) => call.method === "POST" && call.url.includes("/v1/notes/import-folder"));
      expect(imported?.body).toMatchObject({
        path: "D:\\Notes\\ObsidianVault",
        space: "uav-mec-rl",
      });
    });

    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    expect(await screen.findByText("Imported from vault")).toBeInTheDocument();
    expect(within(screen.getByTestId("sidebar")).getByRole("button", { name: /uav-mec-rl\s+2/i })).toBeInTheDocument();
  });

  it("approves an inbox proposal and supersedes the conflict candidate", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: /memory inbox, 3 pending/i }));
    expect(await screen.findByRole("heading", { name: "Memory Inbox" })).toBeInTheDocument();
    expect(screen.getByText("82%")).toBeInTheDocument();
    expect(screen.getByText(/Cloud embeddings are fine for UAV MEC/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Approve & Supersede" }));

    await waitFor(() => {
      const approve = calls.find((call) => call.method === "POST" && call.url.includes("/v1/inbox/mem-inbox-1/approve"));
      expect(approve?.body).toMatchObject({ supersedes_id: "mem-old" });
    });
  });

  it("shows active memories, superseded timeline, and the agent briefing preview", async () => {
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: /memories, 4/i }));
    expect(await screen.findByText("Pinned Core Profile & Preferences")).toBeInTheDocument();
    expect(screen.getByText("Active Evolving Memories")).toBeInTheDocument();
    expect(screen.getByText("Prefer local embeddings for MEC.")).toBeInTheDocument();
    expect(screen.getByText("Agent Briefing")).toBeInTheDocument();
    expect(screen.getByText(/Prefer a local vault/)).toBeInTheDocument();
    expect(screen.getByText(/42 tokens/)).toBeInTheDocument();

    await user.click(screen.getByLabelText("Show Superseded History"));
    expect(await screen.findByText("Superseded History")).toBeInTheDocument();
    expect(screen.getByText("Cloud embeddings are fine for UAV MEC.")).toBeInTheDocument();
  });

  it("renders graph SVG nodes/edges and filters by clicking a node", async () => {
    installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Knowledge Graph" }));
    const graph = await screen.findByRole("img", { name: "Knowledge graph" });
    expect(graph.querySelector("line")).not.toBeNull();
    expect(graph.querySelectorAll("circle").length).toBeGreaterThan(0);
    expect(screen.getByText("MAPPO")).toBeInTheDocument();
    expect(screen.getByText("MEC")).toBeInTheDocument();

    await user.click(screen.getByText("MAPPO"));
    expect(await screen.findByRole("heading", { name: "MAPPO" })).toBeInTheDocument();
    expect(screen.getByText("Connected")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "note-uav" })).toBeInTheDocument();
  });

  it("toggles Live Stream / Batch, injects glossary, and sends an M4 flywheel correction", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await user.click(await screen.findByRole("button", { name: "Voice Capture" }));
    expect(await screen.findByRole("button", { name: "Live Stream (WS)" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("asr-committed")).toBeInTheDocument();
    expect(screen.getByTestId("asr-tentative")).toBeInTheDocument();
    expect(await screen.findByLabelText("embedder model")).toHaveTextContent("local-bilingual-384");
    expect(screen.getByRole("status", { name: /whisper-cs-asr offline/i })).toBeInTheDocument();
    expect(screen.getByText(/MAPPO, MEC, 无人机/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Batch Upload" }));
    expect(screen.getByRole("button", { name: "Batch Upload" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByTestId("asr-committed")).not.toBeInTheDocument();

    await user.type(screen.getByLabelText("Speaker profile"), "author");
    await user.selectOptions(screen.getByLabelText("Denoise"), "spectral");
    const file = new File(["RIFF"], "clip.wav", { type: "audio/wav" });
    await user.upload(screen.getByLabelText("Upload audio file"), file);

    const transcript = await screen.findByLabelText("Transcript");
    expect(transcript).toHaveValue("无人机轨迹规划 with MAPPO");
    await user.clear(transcript);
    await user.type(transcript, "无人机轨迹规划 with MAPPO offload");
    await user.click(screen.getByRole("button", { name: "Send Correction to M4 Flywheel" }));

    await waitFor(() => {
      const feedback = calls.find((call) => call.method === "POST" && call.url.includes("/v1/asr/feedback"));
      expect(feedback?.body).toMatchObject({
        asr_raw: "无人机轨迹规划 with MAPPO",
        user_corrected: "无人机轨迹规划 with MAPPO offload",
        speaker_profile: "author",
      });
    });
    expect(await screen.findByText(/Correction sent to the M4 flywheel/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Save as Note" }));
    await waitFor(() => {
      const saved = calls.find(
        (call) =>
          call.method === "POST" &&
          call.url === "/v1/notes" &&
          isRecord(call.body) &&
          call.body.source === "voice",
      );
      expect(saved?.body).toMatchObject({
        source: "voice",
        body: "无人机轨迹规划 with MAPPO offload",
      });
    });
    expect(await screen.findByRole("button", { name: "Open saved note" })).toBeInTheDocument();
  });

  it("opens Spotlight with Ctrl+K and toggles light / dark theme", async () => {
    const calls = installFetch();
    const user = userEvent.setup({ delay: null });
    render(<App />);

    await screen.findByRole("button", { name: /all notes, 2/i });
    expect(document.documentElement).not.toHaveClass("dark");

    await user.click(screen.getByRole("button", { name: "Switch to dark mode" }));
    expect(document.documentElement).toHaveClass("dark");
    expect(localStorage.getItem("kora-theme")).toBe("dark");

    await user.click(screen.getByRole("button", { name: "Switch to light mode" }));
    expect(document.documentElement).not.toHaveClass("dark");
    expect(localStorage.getItem("kora-theme")).toBe("light");

    await user.keyboard("{Control>}k{/Control}");
    const dialog = await screen.findByRole("dialog", { name: /spotlight search/i });
    await user.type(screen.getByLabelText("Spotlight query"), "UAV MEC");
    await user.click(screen.getByRole("button", { name: "Hybrid RRF" }));
    const option = await screen.findByRole("option", { name: /UAV MEC notes/i });
    await user.click(option);

    await waitFor(() => {
      expect(dialog).not.toBeInTheDocument();
      expect(screen.getByLabelText("Note title")).toHaveValue("UAV MEC notes");
    });
    expect(
      calls.some(
        (call) =>
          call.method === "GET" &&
          call.url.includes("/v1/search") &&
          call.url.includes("mode=hybrid") &&
          call.url.toLowerCase().includes("uav"),
      ),
    ).toBe(true);
  });
});

function installFetch(): FetchCall[] {
  const calls: FetchCall[] = [];
  const notes = new Map<string, NoteDetail>([
    ["note-daily", noteDetail("note-daily", "Daily log", "general", "Morning notes.")],
    [
      "note-uav",
      noteDetail(
        "note-uav",
        "UAV MEC notes",
        "uav-mec-rl",
        "# UAV MEC\n\nMulti-UAV 辅助的 MEC 场景 uses **MAPPO**.\n\n- Offload\n\nSee [[MEC glossary]].\n",
      ),
    ],
  ]);
  const spaces = [
    { space: "general", note_count: 1 },
    { space: "uav-mec-rl", note_count: 1 },
  ];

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
          note_count: notes.size,
          active_memory_count: 4,
          inbox_count: 7,
          entity_count: 6,
          edge_count: 4,
          spaces,
          embedder_model: "local-bilingual-384",
          asr_server_url: "http://127.0.0.1:8000",
          asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream",
          version: "0.3.0",
        });
      }
      if (path === "/v1/briefing") {
        return json({
          markdown: "# Briefing\n- Prefer a local vault.",
          token_estimate: 42,
          pinned_count: 1,
          active_included: 2,
          inbox_pending: 3,
        });
      }
      if (path === "/v1/spaces") {
        return json(spaces);
      }
      if (path === "/v1/asr/health") {
        return json({
          reachable: false,
          asr_server_url: "http://127.0.0.1:8000",
          asr_ws_url: "ws://127.0.0.1:8000/v1/audio/stream",
          upstream: null,
        });
      }
      if (path === "/v1/glossary") {
        return json({
          terms: ["MAPPO", "MEC"],
          entries: [{ term: "MAPPO", score: 4, source_kind: "term" }],
          prompt: "MAPPO, MEC, 无人机",
          token_estimate: 6,
        });
      }
      if (path === "/v1/notes" && method === "GET") {
        return json([...notes.values()].map((item) => item.meta));
      }
      if (path === "/v1/notes" && method === "POST") {
        const payload = record(body);
        const created = noteDetail(
          "note-created",
          stringField(payload, "title") || "Untitled",
          stringField(payload, "space") || "general",
          stringField(payload, "body"),
          stringField(payload, "source") || "human",
        );
        notes.set(created.meta.id, created);
        return json(created, 201);
      }
      if (path === "/v1/notes/import-folder" && method === "POST") {
        const imported = noteDetail("note-imported", "Imported from vault", "uav-mec-rl", "From Obsidian.");
        notes.set(imported.meta.id, imported);
        if (!spaces.some((item) => item.space === "uav-mec-rl")) {
          spaces.push({ space: "uav-mec-rl", note_count: 1 });
        }
        spaces[1] = { space: "uav-mec-rl", note_count: 2 };
        return json({
          imported: 4,
          skipped_unchanged: 2,
          failed: 1,
          doc_ids: ["note-a", "note-b", "note-c", "note-d"],
          errors: ["skip.pdf: unreadable"],
        });
      }
      const notePath = /^\/v1\/notes\/([^/]+)$/.exec(path);
      if (notePath?.[1] && method === "GET") {
        const found = notes.get(decodeURIComponent(notePath[1]));
        return found ? json(found) : json({ error: "not found", code: "not_found" }, 404);
      }
      if (notePath?.[1] && method === "PUT") {
        const payload = record(body);
        const id = decodeURIComponent(notePath[1]);
        const current = notes.get(id);
        const updated = noteDetail(
          id,
          stringField(payload, "title") || current?.meta.title || "Untitled",
          stringField(payload, "space") || current?.meta.space || "general",
          stringField(payload, "body"),
        );
        notes.set(id, updated);
        return json(updated);
      }
      if (path === "/v1/search") {
        return json({
          query: url.searchParams.get("q") ?? "",
          mode: url.searchParams.get("mode") ?? "hybrid",
          hits: [
            {
              doc_id: "note-uav",
              title: "UAV MEC notes",
              space: "uav-mec-rl",
              chunk_index: 0,
              heading: "UAV",
              snippet: "Multi-UAV MEC offload with MAPPO",
              score: 0.041,
              bm25_rank: 1,
              vector_rank: 1,
              tags: ["mappo"],
            },
          ],
        });
      }
      if (path === "/v1/memories/recall") {
        return json([{ memory: memoryRecord("mem-active", "Prefer local embeddings for MEC.", "active"), score: 0.42 }]);
      }
      if (path === "/v1/inbox" && method === "GET") {
        return json([
          {
            memory: memoryRecord("mem-inbox-1", "Prefer local embeddings for UAV MEC.", "inbox", {
              source_agent: "cursor",
              source_doc_ids: ["note-uav"],
            }),
            conflict_candidates: [
              {
                memory: memoryRecord("mem-old", "Cloud embeddings are fine for UAV MEC.", "active"),
                similarity: 0.82,
              },
            ],
          },
        ]);
      }
      const approve = /^\/v1\/inbox\/([^/]+)\/approve$/.exec(path);
      if (approve && method === "POST") {
        return json(memoryRecord(decodeURIComponent(approve[1] ?? "mem-inbox-1"), "Prefer local embeddings for UAV MEC.", "active"));
      }
      if (path === "/v1/graph") {
        return json({
          nodes: [
            node("e1", "MAPPO", "term", 4),
            node("e2", "MEC", "wikilink", 3),
            node("e3", "无人机", "cjk", 5),
            node("e4", "rl", "tag", 1),
          ],
          edges: [{ src_id: "e1", dst_id: "e2", relation: "cooccur", weight: 2 }],
        });
      }
      if (path === "/v1/graph/neighbors") {
        return json({
          matched: node("e1", "MAPPO", "term", 4),
          nodes: [node("e2", "MEC", "wikilink", 3)],
          edges: [],
          doc_ids: ["note-uav"],
          memory_ids: ["mem-active"],
        });
      }
      if (path === "/v1/memories" && method === "GET") {
        const includeSuperseded = url.searchParams.get("include_superseded") === "true";
        const list = [memoryRecord("mem-active", "Prefer local embeddings for MEC.", "active", { pinned: true })];
        if (includeSuperseded) {
          list.push(
            memoryRecord("mem-old", "Cloud embeddings are fine for UAV MEC.", "superseded", {
              superseded_by: "mem-active",
            }),
          );
        }
        return json(list);
      }
      if (path === "/v1/asr/transcribe" && method === "POST") {
        return json({
          transcript: "无人机轨迹规划 with MAPPO",
          glossary_used: "MAPPO, MEC, 无人机",
          saved_note: null,
          upstream: null,
        });
      }
      if (path === "/v1/asr/feedback" && method === "POST") {
        return json({ ok: true, upstream: { stored: true } });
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

function noteDetail(id: string, title: string, space: string, body: string, source = "human"): NoteDetail {
  const meta: NoteRecord = {
    id,
    title,
    space,
    kind: "markdown",
    rel_path: `notes/${id}.md`,
    tags: ["mappo"],
    source,
    content_hash: "abc",
    char_count: body.length,
    created_at: "2026-04-02T00:00:00Z",
    updated_at: "2026-04-02T00:00:00Z",
  };
  return { meta, body, wikilinks: ["MEC glossary"] };
}

function memoryRecord(
  id: string,
  text: string,
  status: MemoryRecord["status"],
  extra: Partial<MemoryRecord> = {},
): MemoryRecord {
  return {
    id,
    text,
    kind: "principle",
    space: "uav-mec-rl",
    status,
    pinned: false,
    importance: 0.8,
    decay_half_life_days: 365,
    access_count: 1,
    last_accessed_at: "2026-04-02T00:00:00Z",
    source_agent: "human",
    source_doc_ids: [],
    superseded_by: null,
    search_tokens: "uav mec",
    created_at: "2026-04-02T00:00:00Z",
    updated_at: "2026-04-02T00:00:00Z",
    effective_strength: 0.8,
    ...extra,
  };
}

function node(id: string, name: string, kind: string, mentionCount: number) {
  return {
    id,
    name,
    kind,
    space: "uav-mec-rl",
    mention_count: mentionCount,
    doc_ids: ["note-uav"],
    memory_ids: [] as string[],
  };
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function stringField(value: Record<string, unknown>, key: string): string {
  const field = value[key];
  return typeof field === "string" ? field : "";
}
