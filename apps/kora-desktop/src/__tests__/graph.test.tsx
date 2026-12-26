import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { KoraClient } from "../api/client";
import type { GraphSnapshot } from "../api/types";
import { I18nProvider, LOCALE_KEY } from "../i18n";
import { GraphView } from "../views/GraphView";

function mockClient(snapshot: GraphSnapshot) {
  const getGraph = vi.fn(async () => snapshot);
  const getGraphNeighbors = vi.fn(async () => ({
    matched: snapshot.nodes[0],
    nodes: [],
    edges: [],
    doc_ids: [],
    memory_ids: [],
  }));
  const rebuildGraph = vi.fn(async () => ({
    notes_indexed: 2,
    memories_indexed: 1,
    entity_count: 2,
    edge_count: 1,
  }));
  return {
    client: {
      getGraph,
      getGraphNeighbors,
      rebuildGraph,
    } as unknown as KoraClient,
    getGraph,
    rebuildGraph,
  };
}

describe("GraphView v3", () => {
  beforeEach(() => {
    localStorage.setItem(LOCALE_KEY, "en");
  });

  afterEach(() => {
    cleanup();
    localStorage.clear();
  });

  it("renders note and entity nodes and opens a note from the inspector", async () => {
    const snapshot: GraphSnapshot = {
      nodes: [
        {
          id: "note:doc-1",
          name: "UAV Plan",
          kind: "note",
          space: "uav",
          mention_count: 2,
          doc_ids: ["doc-1"],
          memory_ids: [],
        },
        {
          id: "ent-1",
          name: "MAPPO",
          kind: "term",
          space: "uav",
          mention_count: 4,
          doc_ids: ["doc-1"],
          memory_ids: [],
        },
      ],
      edges: [{ src_id: "note:doc-1", dst_id: "ent-1", relation: "mentions", weight: 1 }],
    };
    const { client, getGraph } = mockClient(snapshot);
    const onOpenNote = vi.fn();

    render(
      <I18nProvider theme="light">
        <GraphView
          client={client}
          space={null}
          revision={0}
          onOpenNote={onOpenNote}
          onOpenMemory={vi.fn()}
        />
      </I18nProvider>,
    );

    await waitFor(() => expect(getGraph).toHaveBeenCalledWith(expect.objectContaining({ include_notes: true })));
    const noteNode = await screen.findByText("UAV Plan");
    fireEvent.click(noteNode);
    const openBtn = await screen.findByRole("button", { name: "Open Note" });
    fireEvent.click(openBtn);
    expect(onOpenNote).toHaveBeenCalledWith("doc-1");
  });

  it("re-fetches when Display toggles kinds and adjusts visible node cap", async () => {
    const snapshot: GraphSnapshot = {
      nodes: Array.from({ length: 60 }, (_, idx) => ({
        id: `ent-${idx}`,
        name: `Topic-${idx}`,
        kind: "term",
        space: idx % 2 === 0 ? "a" : "b",
        mention_count: 2,
        doc_ids: [],
        memory_ids: [],
      })),
      edges: [],
    };
    const { client, getGraph } = mockClient(snapshot);

    render(
      <I18nProvider theme="light">
        <GraphView
          client={client}
          space={null}
          revision={0}
          onOpenNote={vi.fn()}
          onOpenMemory={vi.fn()}
        />
      </I18nProvider>,
    );

    expect(await screen.findByTestId("graph-space-hint")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    const slider = await screen.findByLabelText("Visible nodes");
    fireEvent.change(slider, { target: { value: "80" } });
    await waitFor(() =>
      expect(getGraph).toHaveBeenLastCalledWith(expect.objectContaining({ max_nodes: 80 })),
    );
  });
});
