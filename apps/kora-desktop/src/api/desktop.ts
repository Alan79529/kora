import type {
  AgentClientInfo,
  AgentConnectResult,
  DesktopInfo,
  PathRegisterResult,
  SkillSyncReport,
  VoiceEngineDiscovery,
  VoiceEngineStatus,
} from "./types";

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

export async function listAgentClients(): Promise<AgentClientInfo[]> {
  if (!isTauriRuntime()) return [];
  try {
    return await invokeCommand<AgentClientInfo[]>("list_agent_clients");
  } catch {
    return [];
  }
}

export async function connectAgentClient(clientId: string): Promise<AgentConnectResult> {
  if (!isTauriRuntime()) {
    throw new Error("Connecting agents requires the Kora desktop app.");
  }
  return invokeCommand<AgentConnectResult>("connect_agent_client", { clientId });
}

export async function disconnectAgentClient(clientId: string): Promise<AgentClientInfo> {
  if (!isTauriRuntime()) {
    throw new Error("Disconnecting agents requires the Kora desktop app.");
  }
  return invokeCommand<AgentClientInfo>("disconnect_agent_client", { clientId });
}

export async function registerKoraInUserPath(): Promise<PathRegisterResult> {
  if (!isTauriRuntime()) {
    throw new Error("PATH registration requires the Kora desktop app.");
  }
  return invokeCommand<PathRegisterResult>("register_kora_in_user_path");
}

export async function syncAllConnectedSkills(): Promise<SkillSyncReport> {
  if (!isTauriRuntime()) {
    throw new Error("Syncing skills requires the Kora desktop app.");
  }
  return invokeCommand<SkillSyncReport>("sync_all_connected_skills");
}

export function buildMcpConfigSnippet(info: {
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

export function buildCodexTomlSnippet(info: {
  kora_home: string;
  mcp_exe_path: string;
}): string {
  const esc = (v: string) => v.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  return [
    "[mcp_servers.kora]",
    `command = "${esc(info.mcp_exe_path)}"`,
    "args = []",
    "",
    "[mcp_servers.kora.env]",
    `KORA_HOME = "${esc(info.kora_home)}"`,
  ].join("\n");
}

export function buildOpenCodeSnippet(info: {
  kora_home: string;
  mcp_exe_path: string;
}): string {
  return JSON.stringify(
    {
      mcp: {
        kora: {
          type: "local",
          command: [info.mcp_exe_path],
          environment: {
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
