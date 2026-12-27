import { defineConfig } from "@playwright/test";
import fs from "node:fs";

const chromePath = "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
const edgePath = "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";

function detectWindowsBrowser(): string | undefined {
  if (process.platform !== "win32") {
    return undefined;
  }
  if (fs.existsSync(chromePath)) {
    return chromePath;
  }
  if (fs.existsSync(edgePath)) {
    return edgePath;
  }
  return undefined;
}

const executablePath = detectWindowsBrowser();

export default defineConfig({
  testDir: "./tests",
  timeout: 60_000,
  workers: 1,
  retries: 0,
  reporter: [["list"]],
  use: {
    viewport: { width: 1440, height: 900 },
    launchOptions: executablePath ? { executablePath } : {},
  },
});
