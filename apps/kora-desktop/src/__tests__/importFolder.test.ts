import { afterEach, describe, expect, it, vi } from "vitest";
import { KoraClient } from "../api/client";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("KoraClient.importFolder", () => {
  it("POSTs /v1/notes/import-folder and returns the import report", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      expect(url).toBe("http://127.0.0.1:7788/v1/notes/import-folder");
      expect(init?.method).toBe("POST");
      expect(init?.body).toBe(
        JSON.stringify({
          path: "D:\\Notes\\ObsidianVault",
          space: "uav-mec-rl",
          max_files: 500,
        }),
      );
      return new Response(
        JSON.stringify({
          imported: 4,
          skipped_unchanged: 2,
          failed: 1,
          doc_ids: ["note-a", "note-b", "note-c", "note-d"],
          errors: ["skip.pdf: unreadable"],
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new KoraClient("http://127.0.0.1:7788");
    const report = await client.importFolder({
      path: "D:\\Notes\\ObsidianVault",
      space: "uav-mec-rl",
      max_files: 500,
    });

    expect(report).toEqual({
      imported: 4,
      skipped_unchanged: 2,
      failed: 1,
      doc_ids: ["note-a", "note-b", "note-c", "note-d"],
      errors: ["skip.pdf: unreadable"],
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("omits blank space so the vault can auto-detect from subfolders", async () => {
    const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      expect(init?.body).toBe(JSON.stringify({ path: "D:\\Notes\\ObsidianVault" }));
      return new Response(
        JSON.stringify({
          imported: 1,
          skipped_unchanged: 0,
          failed: 0,
          doc_ids: ["note-1"],
          errors: [],
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new KoraClient("http://127.0.0.1:7788");
    await client.importFolder({ path: "D:\\Notes\\ObsidianVault", space: "   " });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});
