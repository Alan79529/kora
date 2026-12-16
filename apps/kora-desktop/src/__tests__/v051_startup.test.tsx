import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "@testing-library/jest-dom/vitest";
import { App } from "../App";
import type { HealthResponse } from "../api/types";
import { ONBOARDING_KEY } from "../i18n";

beforeEach(() => {
  localStorage.setItem(ONBOARDING_KEY, "1");
  localStorage.setItem("kora-locale", "en");
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.classList.remove("dark");
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("Kora v0.5.2 startup", () => {
  it("retries getHealth and shows a calm loading banner instead of an unreachable error", async () => {
    let healthAttempts = 0;
    stubFetch(() => {
      healthAttempts += 1;
      if (healthAttempts < 3) {
        return json({ error: "starting" }, 503);
      }
      return json(healthPayload());
    });

    render(<App />);

    expect(await screen.findByTestId("startup-banner")).toHaveTextContent("Starting local vault…");
    expect(screen.queryByText("Local vault is unreachable")).not.toBeInTheDocument();

    await waitFor(() => {
      expect(screen.queryByTestId("startup-banner")).not.toBeInTheDocument();
    });
    expect(await screen.findByTestId("sidebar")).toBeInTheDocument();
    expect(screen.queryByText("Local vault is unreachable")).not.toBeInTheDocument();
    expect(healthAttempts).toBeGreaterThanOrEqual(3);
  });

  it("shows a non-blocking indexing banner and polls health until the upgrade finishes", async () => {
    let healthAttempts = 0;
    stubFetch(() => {
      healthAttempts += 1;
      const active = healthAttempts < 2;
      return json(
        healthPayload({
          active,
          completed: active ? 4 : 16,
          total: 16,
          embedder_model: "bge-small-zh-v1.5-onnx",
        }),
      );
    });

    render(<App />);

    expect(await screen.findByTestId("indexing-banner")).toHaveTextContent("4 / 16");
    expect(screen.getByTestId("sidebar")).toBeInTheDocument();
    expect(screen.queryByTestId("startup-banner")).not.toBeInTheDocument();

    await waitFor(
      () => {
        expect(screen.queryByTestId("indexing-banner")).not.toBeInTheDocument();
      },
      { timeout: 8_000 },
    );
    expect(healthAttempts).toBeGreaterThanOrEqual(2);
  });
});

function stubFetch(health: () => Response) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const raw = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const path = new URL(raw, "http://127.0.0.1:7788").pathname;
      if (path === "/health") return health();
      if (path === "/v1/briefing") {
        return json({
          markdown: "# Briefing",
          token_estimate: 12,
          pinned_count: 0,
          active_included: 0,
          inbox_pending: 0,
        });
      }
      if (path === "/v1/spaces") return json([{ space: "general", note_count: 1 }]);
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

function healthPayload(
  indexing: HealthResponse["indexing"] = {
    active: false,
    completed: 0,
    total: 0,
    embedder_model: "local-bilingual-hash-384",
  },
): HealthResponse {
  return {
    kora_home: "D:\\kora_data",
    note_count: 2,
    active_memory_count: 1,
    inbox_count: 0,
    entity_count: 3,
    edge_count: 1,
    spaces: [{ space: "general", note_count: 1 }],
    embedder_model: indexing?.embedder_model ?? "local-bilingual-hash-384",
    asr_server_url: "http://127.0.0.1:8000",
    version: "0.5.2",
    indexing,
  };
}

function json(payload: unknown, status = 200): Response {
  return new Response(JSON.stringify(payload), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}
