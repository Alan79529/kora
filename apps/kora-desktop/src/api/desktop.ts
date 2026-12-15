import type { DesktopInfo, VoiceEngineDiscovery, VoiceEngineStatus } from "./types";

export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") return false;
  const host = window as Window & { __TAURI_INTERNALS__?: unknown };
  return Boolean(host.__TAURI_INTERNALS__);
}

export async function getDesktopInfo(): Promise<DesktopInfo | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invokeCommand<DesktopInfo>("get_desktop_info");
  } catch {
    return null;
  }
}

export async function pickFolder(options?: {
  title?: string;
  defaultPath?: string;
}): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  try {
    const title = options?.title;
    const defaultPath = options?.defaultPath;
    const picked = await invokeCommand<string | null>("pick_folder", {
      title,
      defaultPath,
      default_path: defaultPath,
    });
    if (typeof picked !== "string" || !picked.trim()) return null;
    return picked;
  } catch {
    return null;
  }
}

export async function discoverVoiceEngine(): Promise<VoiceEngineDiscovery | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invokeCommand<VoiceEngineDiscovery>("discover_voice_engine");
  } catch {
    return null;
  }
}

export async function getVoiceEngineStatus(): Promise<VoiceEngineStatus | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invokeCommand<VoiceEngineStatus>("get_voice_engine_status");
  } catch {
    return null;
  }
}

export async function startVoiceEngine(req: {
  model_path: string;
  repo_path: string;
  port?: number;
}): Promise<VoiceEngineStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Voice engine control requires the Kora desktop app.");
  }
  return invokeCommand<VoiceEngineStatus>("start_voice_engine", { req });
}

export async function stopVoiceEngine(): Promise<VoiceEngineStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Voice engine control requires the Kora desktop app.");
  }
  return invokeCommand<VoiceEngineStatus>("stop_voice_engine");
}

export function buildCursorMcpSnippet(info: {
  kora_home: string;
  mcp_exe_path: string;
}): string {
  return JSON.stringify(
    {
      mcpServers: {
        kora: {
          command: info.mcp_exe_path,
          args: [],
          env: {
            KORA_HOME: info.kora_home,
          },
        },
      },
    },
    null,
    2,
  );
}

async function invokeCommand<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}
