import { Minus, Square, X, Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { isTauriRuntime } from "../api/desktop";
import { useI18n } from "../i18n";

export function TitleBar() {
  const { t } = useI18n();
  const [maximized, setMaximized] = useState(false);
  const desktop = isTauriRuntime();

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        if (active) setMaximized(await win.isMaximized());
        unlisten = await win.onResized(async () => {
          if (active) setMaximized(await win.isMaximized());
        });
      } catch {
        // Window API may be mocked in tests.
      }
    })();
    return () => {
      active = false;
      unlisten?.();
    };
  }, [desktop]);

  if (!desktop) return null;

  async function withWindow(action: (win: Awaited<ReturnType<typeof import("@tauri-apps/api/window")["getCurrentWindow"]>>) => Promise<void>) {
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await action(getCurrentWindow());
    } catch {
      // Ignore outside Tauri runtime.
    }
  }

  return (
    <div
      data-testid="titlebar"
      className="flex h-[34px] shrink-0 select-none items-center border-b border-line"
    >
      <div
        data-tauri-drag-region
        onDoubleClick={() => void withWindow((win) => win.toggleMaximize())}
        className="flex h-full w-[228px] shrink-0 items-center border-r border-line bg-sidebar px-3.5"
      >
        <span className="text-[12px] font-semibold tracking-[-0.02em] text-muted">Kora</span>
      </div>
      <div
        data-tauri-drag-region
        onDoubleClick={() => void withWindow((win) => win.toggleMaximize())}
        className="flex h-full min-w-0 flex-1 items-center justify-end bg-canvas"
      >
        <div className="flex h-full items-center">
          <button
            type="button"
            aria-label={t("titlebar.minimize")}
            onClick={() => void withWindow((win) => win.minimize())}
            className="grid h-full w-11 place-items-center text-muted hover:bg-sidebar hover:text-ink"
          >
            <Minus size={13} strokeWidth={1.6} aria-hidden />
          </button>
          <button
            type="button"
            aria-label={maximized ? t("titlebar.restore") : t("titlebar.maximize")}
            onClick={() => void withWindow((win) => win.toggleMaximize())}
            className="grid h-full w-11 place-items-center text-muted hover:bg-sidebar hover:text-ink"
          >
            {maximized ? (
              <Copy size={11.5} strokeWidth={1.6} aria-hidden />
            ) : (
              <Square size={11.5} strokeWidth={1.6} aria-hidden />
            )}
          </button>
          <button
            type="button"
            aria-label={t("titlebar.close")}
            onClick={() => void withWindow((win) => win.close())}
            className="grid h-full w-11 place-items-center text-muted hover:bg-[#e81123] hover:text-white"
          >
            <X size={13.5} strokeWidth={1.6} aria-hidden />
          </button>
        </div>
      </div>
    </div>
  );
}
