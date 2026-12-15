import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import type { KoraClient } from "../api/client";
import type { GraphNeighborhood, GraphNode, GraphRebuildReport, GraphSnapshot } from "../api/types";
import { I18nProvider } from "../i18n";
import { GraphView } from "../views/GraphView";

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.clearAllMocks();
});

beforeEach(() => {
  localStorage.setItem("kora-locale", "en");
  localStorage.setItem("kora-onboarding-done", "1");
});

describe("GraphView v0.4.0", () => {
  it("requests include_notes by default and draws small Obsidian-style note and entity circles", async () => {
    const client = createClient();
    renderGraph(client);

    await screen.findByRole("img", { name: "Knowledge graph" });
    expect(client.getGraph).toHaveBeenCalledWith(
      expect.objectContaining({
        include_notes: true,
        max_nodes: 60,
        min_mentions: 1,
        kinds: ["wikilink", "tag", "cjk", "term"],
      }),
    );

    const graph = screen.getByRole("img", { name: "Knowledge graph" });
    const note = graph.querySelector('circle[data-kind="note"]');
    const entity = graph.querySelector('circle[data-kind="term"]');
    expect(note).not.toBeNull();
    expect(entity).not.toBeNull();
    for (const circle of graph.querySelectorAll("circle[data-kind]")) {
      expect(Number(circle.getAttribute("r"))).toBeLessThanOrEqual(12);
    }
  });

  it("re-fetches when Filters toggles term off and changes max nodes", async () => {
    const client = createClient();
    const user = userEvent.setup({ delay: null });
    renderGraph(client);

    await screen.findByRole("img", { name: "Knowledge graph" });
    await user.click(screen.getByRole("button", { name: "Filters" }));

    const panel = await screen.findByRole("dialog", { name: "Filters" });
    await user.click(within(panel).getByRole("button", { name: "Term" }));
    fireEvent.change(within(panel).getByLabelText("Max Nodes"), { target: { value: "80" } });

    await waitFor(() => {
      expect(client.getGraph).toHaveBeenCalledWith(
        expect.objectContaining({
          include_notes: true,
          max_nodes: 80,
          min_mentions: 1,
          kinds: ["wikilink", "tag", "cjk"],
        }),
      );
    });
  });

  it("rebuilds the graph and shows notes / entities / edges feedback", async () => {
    const client = createClient();
    const user = userEvent.setup({ delay: null });
    renderGraph(client);

    await screen.findByRole("img", { name: "Knowledge graph" });
    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.click(screen.getByRole("button", { name: "Rebuild Clean Graph" }));

    await waitFor(() => expect(client.rebuildGraph).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("status")).toHaveTextContent(/12\s*\/\s*9\s*\/\s*7/);
    await waitFor(() => expect(client.getGraph.mock.calls.length).toBeGreaterThanOrEqual(2));
  });

  it("opens a note from the inspector when a note node is selected", async () => {
    const client = createClient();
    const onOpenNote = vi.fn();
    const user = userEvent.setup({ delay: null });
    renderGraph(client, { onOpenNote });

    const graph = await screen.findByRole("img", { name: "Knowledge graph" });
    const note = graph.querySelector('circle[data-kind="note"]');
    expect(note).not.toBeNull();
    await user.click(note!);

    expect(await screen.findByRole("heading", { name: "UAV MEC notes" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Note" }));
    expect(onOpenNote).toHaveBeenCalledWith("note-uav");
  });
});

function renderGraph(
  client: ReturnType<typeof createClient>,
  extras: { onOpenNote?: (id: string) => void } = {},
) {
  return render(
    <I18nProvider theme="light">
      <GraphView
        client={client as unknown as KoraClient}
        space={null}
        spaces={[{ space: "uav-mec-rl", note_count: 1 }]}
        revision={0}
        onSpaceChange={vi.fn()}
        onOpenNote={extras.onOpenNote ?? vi.fn()}
        onOpenMemory={vi.fn()}
      />
    </I18nProvider>,
  );
}

function createClient() {
  const snapshot: GraphSnapshot = {
    nodes: [
      graphNode("n1", "UAV MEC notes", "note", 1, ["note-uav"]),
      graphNode("e1", "MAPPO", "term", 4, ["note-uav"]),
      graphNode("e2", "MEC", "wikilink", 3, ["note-uav"]),
      graphNode("e3", "无人机", "cjk", 5, ["note-uav"]),
    ],
    edges: [
      { src_id: "n1", dst_id: "e1", relation: "mentions", weight: 1 },
      { src_id: "e1", dst_id: "e2", relation: "cooccur", weight: 2 },
    ],
  };
  const neighborhood: GraphNeighborhood = {
    matched: snapshot.nodes[1]!,
    nodes: [snapshot.nodes[2]!],
    edges: [],
    doc_ids: ["note-uav"],
    memory_ids: ["mem-active"],
  };
  const rebuilt: GraphRebuildReport = {
    notes_indexed: 12,
    memories_indexed: 4,
    entity_count: 9,
    edge_count: 7,
  };
  return {
    getGraph: vi.fn().mockResolvedValue(snapshot),
    getGraphNeighbors: vi.fn().mockResolvedValue(neighborhood),
    rebuildGraph: vi.fn().mockResolvedValue(rebuilt),
  };
}

function graphNode(id: string, name: string, kind: string, mentionCount: number, docIds: string[]): GraphNode {
  return {
    id,
    name,
    kind,
    space: "uav-mec-rl",
    mention_count: mentionCount,
    doc_ids: docIds,
    memory_ids: [],
  };
}
