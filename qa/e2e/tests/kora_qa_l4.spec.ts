import { expect, test, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";

const WEB_URL = (process.env.KORA_QA_WEB_URL || "").replace(/\/$/, "");
const SCREENSHOT_DIR = process.env.KORA_QA_SCREENSHOT_DIR || "";
const REPORT_PATH = process.env.KORA_QA_REPORT_PATH || "";

type L4Report = {
  journeys_ok: boolean;
  console_errors: string[];
  overflow_violations: string[];
  aspect_violations: string[];
  badge_violations: string[];
  code_leak_violations: string[];
  screenshots: string[];
};

function emptyReport(): L4Report {
  return {
    journeys_ok: true,
    console_errors: [],
    overflow_violations: [],
    aspect_violations: [],
    badge_violations: [],
    code_leak_violations: [],
    screenshots: [],
  };
}

function loadReport(): L4Report {
  if (!REPORT_PATH || !fs.existsSync(REPORT_PATH)) {
    return emptyReport();
  }
  try {
    const parsed = JSON.parse(fs.readFileSync(REPORT_PATH, "utf8")) as Partial<L4Report>;
    return {
      journeys_ok: parsed.journeys_ok ?? true,
      console_errors: Array.isArray(parsed.console_errors) ? parsed.console_errors : [],
      overflow_violations: Array.isArray(parsed.overflow_violations)
        ? parsed.overflow_violations
        : [],
      aspect_violations: Array.isArray(parsed.aspect_violations) ? parsed.aspect_violations : [],
      badge_violations: Array.isArray(parsed.badge_violations) ? parsed.badge_violations : [],
      code_leak_violations: Array.isArray(parsed.code_leak_violations)
        ? parsed.code_leak_violations
        : [],
      screenshots: Array.isArray(parsed.screenshots) ? parsed.screenshots : [],
    };
  } catch {
    return emptyReport();
  }
}

const report: L4Report = loadReport();

const CODE_LEAK_RE =
  /\b(kora_find|kora_dream|kora_remember|CONTRADICT|SUPERSEDE|DUPLICATE|COMPLEMENT)\b/;
const HEADING_LEAK_RE = /^##\s/m;

function writeReport(): void {
  if (!REPORT_PATH) {
    return;
  }
  fs.mkdirSync(path.dirname(REPORT_PATH), { recursive: true });
  fs.writeFileSync(REPORT_PATH, `${JSON.stringify(report, null, 2)}\n`, "utf8");
}

function attachCollectors(page: Page): void {
  page.on("console", (msg) => {
    if (msg.type() === "error") {
      report.console_errors.push(`console.error: ${msg.text()}`);
    }
  });
  page.on("pageerror", (err) => {
    report.console_errors.push(`pageerror: ${err.message}`);
  });
  page.on("response", (response) => {
    if (response.status() >= 500) {
      report.console_errors.push(`http ${response.status()} ${response.url()}`);
    }
  });
}

async function capture(page: Page, filename: string): Promise<void> {
  if (!SCREENSHOT_DIR) {
    return;
  }
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  const dest = path.join(SCREENSHOT_DIR, filename);
  await page.screenshot({ path: dest, fullPage: false });
  report.screenshots.push(filename);
}

async function openQuadrant(
  page: Page,
  locale: "zh-CN" | "en",
  theme: "light" | "dark",
  width: number,
  height: number,
): Promise<void> {
  if (!WEB_URL) {
    throw new Error("KORA_QA_WEB_URL is required");
  }
  await page.setViewportSize({ width, height });
  await page.addInitScript(
    ({ nextLocale, nextTheme }) => {
      localStorage.setItem("kora-onboarding-done", "1");
      localStorage.setItem("kora-locale", nextLocale);
      localStorage.setItem("kora-theme", nextTheme);
    },
    { nextLocale: locale, nextTheme: theme },
  );
  await page.goto(WEB_URL, { waitUntil: "domcontentloaded" });
  await expect(page.getByTestId("sidebar")).toBeVisible();
  await expect(page.getByTestId("startup-banner")).toHaveCount(0, { timeout: 20_000 });
}

async function auditScreen(page: Page, label: string): Promise<void> {
  const overflow = await page.evaluate(() => {
    return document.documentElement.scrollWidth > window.innerWidth + 1;
  });
  if (overflow) {
    const metrics = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
    }));
    report.overflow_violations.push(
      `${label}: scrollWidth=${metrics.scrollWidth} innerWidth=${metrics.innerWidth}`,
    );
  }

  const aspectHits = await page.evaluate(() => {
    const hits: string[] = [];
    const nodes = Array.from(document.querySelectorAll("button, .pill"));
    for (const node of nodes) {
      const el = node as HTMLElement;
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden" || Number(style.opacity) === 0) {
        continue;
      }
      const rect = el.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1) {
        continue;
      }
      const text = (el.innerText || "").trim();
      if (el.tagName === "BUTTON" && text.length < 2) {
        continue;
      }
      const isListCard =
        el.tagName === "BUTTON" &&
        el.classList.contains("w-full") &&
        rect.width >= 180 &&
        text.includes("\n");
      const verticallyCrushed = rect.height > rect.width * 1.15;
      const overlyTallAction = !isListCard && rect.height > 48;
      if (verticallyCrushed || overlyTallAction) {
        hits.push(
          `${el.tagName.toLowerCase()} "${text.slice(0, 40)}" ${Math.round(rect.width)}x${Math.round(rect.height)}`,
        );
      }
    }
    return hits;
  });
  for (const hit of aspectHits) {
    report.aspect_violations.push(`${label}: ${hit}`);
  }

  const badgeHits = await page.evaluate(() => {
    const hits: string[] = [];
    const cards = Array.from(document.querySelectorAll("article"));
    for (const card of cards) {
      const pills = Array.from(
        card.querySelectorAll('[data-testid^="relation-pill-"]'),
      ) as HTMLElement[];
      if (pills.length < 2) {
        continue;
      }
      const boxes = pills
        .map((pill) => ({ pill, rect: pill.getBoundingClientRect() }))
        .filter((item) => item.rect.width > 0 && item.rect.height > 0)
        .sort((a, b) => a.rect.left - b.rect.left);
      for (let i = 0; i < boxes.length - 1; i += 1) {
        const a = boxes[i].rect;
        const b = boxes[i + 1].rect;
        if (Math.abs(a.top - b.top) < 12) {
          const gap = b.left - a.right;
          if (gap > 24) {
            hits.push(
              `${boxes[i].pill.getAttribute("data-testid")} -> ${boxes[i + 1].pill.getAttribute("data-testid")} gap=${gap.toFixed(1)}`,
            );
          }
        }
      }
    }
    return hits;
  });
  for (const hit of badgeHits) {
    report.badge_violations.push(`${label}: ${hit}`);
  }

  const visible = await page.evaluate(() => {
    const clone = document.body.cloneNode(true) as HTMLElement;
    clone.querySelectorAll("pre, code, textarea, .cm-content").forEach((node) => node.remove());
    return clone.innerText || "";
  });
  if (HEADING_LEAK_RE.test(visible)) {
    report.code_leak_violations.push(`${label}: raw Markdown heading leaked`);
  }
  const leakMatch = visible.match(CODE_LEAK_RE);
  if (leakMatch) {
    report.code_leak_violations.push(`${label}: leaked token ${leakMatch[0]}`);
  }
}

async function clickNav(page: Page, zh: string, en: string): Promise<void> {
  const button = page
    .getByTestId("sidebar")
    .getByRole("navigation")
    .getByRole("button", { name: new RegExp(`^(${zh}|${en})`) })
    .first();
  await button.click();
}

async function clickSettings(page: Page): Promise<void> {
  await page
    .getByTestId("sidebar")
    .getByRole("button", { name: /^(设置|Settings)$/ })
    .first()
    .click();
}

async function runJourney(label: string, work: () => Promise<void>): Promise<void> {
  try {
    await work();
  } catch (err) {
    report.journeys_ok = false;
    throw err;
  }
}

test.afterEach(() => {
  writeReport();
});

test.afterAll(() => {
  writeReport();
});

test("zh-CN dark memory graph settings journeys", async ({ page }) => {
  attachCollectors(page);
  await runJourney("zh-CN dark", async () => {
    await openQuadrant(page, "zh-CN", "dark", 1440, 900);
    await clickNav(page, "记忆", "Memory");
    await expect(page.getByTestId("memory-activity-bar")).toBeVisible();
    const pills = page.locator('[data-testid^="relation-pill-"]');
    await expect(pills.first()).toBeVisible();
    const pillBox = await pills.first().boundingBox();
    const cardBox = await pills.first().locator("xpath=ancestor::article[1]").boundingBox();
    expect(pillBox && cardBox).toBeTruthy();
    expect(pillBox!.x).toBeGreaterThan(cardBox!.x + cardBox!.width * 0.4);
    await auditScreen(page, "01_memory_zh_dark");
    await capture(page, "01_memory_zh_dark.png");

    await page.getByRole("button", { name: "预览 AI 视角" }).click();
    const preview = page.getByTestId("briefing-preview-list");
    await expect(preview).toBeVisible();
    await expect(preview).not.toContainText("##");
    await auditScreen(page, "02_briefing_zh_dark");
    await capture(page, "02_briefing_zh_dark.png");
    await page.getByRole("button", { name: "完成" }).click();
    await expect(preview).toHaveCount(0);

    const memoryCard = page.locator("article.group").first();
    await memoryCard.scrollIntoViewIfNeeded();
    await memoryCard.hover();
    await memoryCard.getByRole("button", { name: "删除" }).click();
    const confirm = page.getByTestId("confirm-delete-pill");
    await expect(confirm).toBeVisible();
    const confirmBox = await confirm.boundingBox();
    expect(confirmBox).toBeTruthy();
    expect(confirmBox!.width).toBeGreaterThan(confirmBox!.height);
    await auditScreen(page, "03_delete_pill_zh_dark");
    await capture(page, "03_delete_pill_zh_dark.png");
    await memoryCard.getByRole("button", { name: "取消", exact: true }).click();
    await expect(confirm).toHaveCount(0);

    await clickNav(page, "图谱", "Graph");
    const graph = page.locator("svg[role='img'], canvas");
    await expect(graph.first()).toBeVisible();
    await expect
      .poll(async () => page.locator("svg circle, svg line, svg text, canvas").count())
      .toBeGreaterThan(0);
    await auditScreen(page, "05_graph_zh_dark");
    await capture(page, "05_graph_zh_dark.png");

    await clickSettings(page);
    await page.getByRole("button", { name: /查看手动配置|Manual configuration/ }).click();
    await page.getByRole("button", { name: /标准 JSON|Standard JSON/ }).click();
    const snippet = page.getByTestId("manual-mcp-snippet");
    await expect(snippet).toBeVisible();
    await expect(snippet).toContainText("mcpServers");
    await page.getByRole("button", { name: "Codex (TOML)" }).click();
    await expect(snippet).toContainText("[mcp_servers.kora]");
    await page.getByRole("button", { name: "OpenCode" }).click();
    await expect(snippet).toContainText('"type": "local"');
    for (const source of [
      "Antigravity",
      "Cursor",
      "WhisperFlow",
      "Codex",
      "Claude Code",
      "WorkBuddy",
    ]) {
      await expect(page.getByText(source, { exact: true }).first()).toBeVisible();
    }
    await auditScreen(page, "06_settings_zh_dark");
    await capture(page, "06_settings_zh_dark.png");

    const diagnosticsBtn = page.getByTestId("copy-diagnostics-btn");
    await diagnosticsBtn.scrollIntoViewIfNeeded();
    await expect(diagnosticsBtn).toBeVisible();
    await auditScreen(page, "09_settings_diagnostics_zh_dark");
    await capture(page, "09_settings_diagnostics_zh_dark.png");
  });
});

test("zh-CN light notes split preview", async ({ page }) => {
  attachCollectors(page);
  await runJourney("zh-CN light notes", async () => {
    await openQuadrant(page, "zh-CN", "light", 1440, 900);
    await clickNav(page, "笔记", "Notes");
    await page.getByRole("button", { name: /QA Linked Note/ }).click();
    await page.getByRole("button", { name: /分栏|Split/ }).click();
    await expect(page.locator(".wikilink").first()).toBeVisible();
    await expect(page.getByText(/被以下笔记引用|Linked from/)).toBeVisible();
    await auditScreen(page, "04_notes_zh_light");
    await capture(page, "04_notes_zh_light.png");
  });
});

test("en dark memory preview", async ({ page }) => {
  attachCollectors(page);
  await runJourney("en dark memory", async () => {
    await openQuadrant(page, "en", "dark", 1440, 900);
    await clickNav(page, "记忆", "Memory");
    await expect(page.getByRole("heading", { name: "Memory" })).toBeVisible();
    await expect(page.getByTestId("memory-activity-bar")).toBeVisible();
    await expect(page.locator('[data-testid^="relation-pill-"]').first()).toBeVisible();
    await page.getByRole("button", { name: "AI Preview" }).click();
    await expect(page.getByTestId("briefing-preview-list")).toBeVisible();
    await auditScreen(page, "07_memory_en_dark");
    await capture(page, "07_memory_en_dark.png");
    await page.getByRole("button", { name: "Done" }).click();
  });
});

test("en light compact settings overflow", async ({ page }) => {
  attachCollectors(page);
  await runJourney("en light compact settings", async () => {
    await openQuadrant(page, "en", "light", 1024, 700);
    await clickSettings(page);
    await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
    await auditScreen(page, "08_settings_en_light");
    await capture(page, "08_settings_en_light.png");
    const overflow = await page.evaluate(() => {
      return document.documentElement.scrollWidth > window.innerWidth + 1;
    });
    expect(overflow).toBeFalsy();
  });
});

test("zh-CN dark onboarding connect grid fits viewport with 10 clients", async ({ page }) => {
  attachCollectors(page);
  await runJourney("zh-CN dark onboarding connect", async () => {
    await openQuadrant(page, "zh-CN", "dark", 1280, 820);
    await page.evaluate(() => {
      const mockClients = [
        { id: "cursor", name: "Cursor", config_path: "", status: "connected", command_in_use: "kora-mcp", has_space_warning: false },
        { id: "claude_code", name: "Claude Code", config_path: "", status: "available", command_in_use: null, has_space_warning: false },
        { id: "codex", name: "Codex", config_path: "", status: "available", command_in_use: null, has_space_warning: false },
        { id: "antigravity", name: "Antigravity", config_path: "", status: "available", command_in_use: null, has_space_warning: false },
        { id: "workbuddy", name: "WorkBuddy", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
        { id: "opencode", name: "OpenCode", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
        { id: "claude_desktop", name: "Claude Desktop", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
        { id: "windsurf", name: "Windsurf", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
        { id: "qoder", name: "Qoder", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
        { id: "trae", name: "Trae", config_path: "", status: "not_found", command_in_use: null, has_space_warning: false },
      ];
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
        invoke: async (cmd: string) => {
          if (cmd === "list_agent_clients") return mockClients;
          if (cmd === "get_desktop_info") {
            return {
              api_base_url: window.location.origin,
              kora_home: "D:\\kora_data",
              mcp_exe_path: "kora-mcp",
              version: "4.2.0",
            };
          }
          return null;
        },
      };
    });

    try {
      await page.getByTestId("sidebar").getByRole("button", { name: "使用引导" }).click();
      const dialog = page.getByTestId("onboarding-dialog");
      await expect(dialog).toBeVisible();
      const connectTab = dialog.getByRole("tab", { name: "连接 AI 助手" });
      await connectTab.click();
      await expect(connectTab).toHaveAttribute("aria-pressed", "true");
      const grid = page.getByTestId("onboarding-agent-grid");
      await expect(grid.locator("li")).toHaveCount(10);
      await page.waitForTimeout(200);

      // Verify 2-column geometry and strict viewport containment at default 1280x820
      const geom = await page.evaluate(() => {
        const dlg = document.querySelector('[data-testid="onboarding-dialog"]')!.getBoundingClientRect();
        const header = document.querySelector('[data-testid="onboarding-dialog"] h1')!.getBoundingClientRect();
        const footer = document.querySelector('[data-testid="onboarding-dialog"] footer')!.getBoundingClientRect();
        const items = Array.from(document.querySelectorAll('[data-testid="onboarding-agent-grid"] li')).map((el) =>
          el.getBoundingClientRect(),
        );
        const xs = new Set(items.map((r) => Math.round(r.left)));
        return {
          vh: window.innerHeight,
          dlgTop: dlg.top,
          dlgBottom: dlg.bottom,
          headerTop: header.top,
          footerBottom: footer.bottom,
          colCount: xs.size,
        };
      });
      expect(geom.colCount).toBe(2);
      expect(geom.dlgTop).toBeGreaterThanOrEqual(16);
      expect(geom.dlgBottom).toBeLessThanOrEqual(geom.vh - 16);
      expect(geom.headerTop).toBeGreaterThanOrEqual(geom.dlgTop);
      expect(geom.footerBottom).toBeLessThanOrEqual(geom.dlgBottom + 1);

      await auditScreen(page, "10_onboarding_connect_zh_dark");
      await capture(page, "10_onboarding_connect_zh_dark.png");

      // Also verify minimum desktop window height (1024x620) never clips header or footer
      await page.setViewportSize({ width: 1024, height: 620 });
      const compactGeom = await page.evaluate(() => {
        const dlg = document.querySelector('[data-testid="onboarding-dialog"]')!.getBoundingClientRect();
        const header = document.querySelector('[data-testid="onboarding-dialog"] h1')!.getBoundingClientRect();
        const footer = document.querySelector('[data-testid="onboarding-dialog"] footer')!.getBoundingClientRect();
        return {
          vh: window.innerHeight,
          dlgTop: dlg.top,
          dlgBottom: dlg.bottom,
          headerTop: header.top,
          footerBottom: footer.bottom,
        };
      });
      expect(compactGeom.dlgTop).toBeGreaterThanOrEqual(16);
      expect(compactGeom.dlgBottom).toBeLessThanOrEqual(compactGeom.vh - 16);
      expect(compactGeom.headerTop).toBeGreaterThanOrEqual(compactGeom.dlgTop);
      expect(compactGeom.footerBottom).toBeLessThanOrEqual(compactGeom.dlgBottom + 1);

      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
    } finally {
      await page.evaluate(() => {
        delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
      });
    }
  });
});
