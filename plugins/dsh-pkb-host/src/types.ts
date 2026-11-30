/** Minimal Cordis/DSH host types used by this out-of-tree plugin. */

export type ApprovalOutcome = 'allowed-once' | 'rejected' | 'cancelled' | 'unavailable'

export interface ToolExecuteContext {
  agent?: {
    id?: string
    cwd?: string
    session?: {
      header?: {
        cwd?: string
      }
    }
  }
  callId?: string
  signal?: AbortSignal
}

export interface ToolDefinition {
  name: string
  description: string
  parameters: Record<string, unknown>
  output: {
    schema: Record<string, unknown>
    render: (args: unknown, value: unknown) => Array<{ type: 'text'; text: string }>
  }
  execute: (args: Record<string, unknown>, exec: ToolExecuteContext) => Promise<unknown>
}

export interface HttpRouteRegistration {
  kind: 'exact' | 'prefix'
  path: string
  handler: (req: NodeJS.ReadableStream & { method?: string; url?: string }, res: {
    writeHead: (code: number, headers?: Record<string, string>) => void
    end: (body?: string) => void
  }) => void | Promise<void>
}

export interface Context {
  effect: (fn: () => void | (() => void), label?: string) => void
  tools: {
    register: (tool: unknown) => void
  }
  systemPrompt: {
    section: (opts: {
      name: string
      order: number
      text: string | (() => string)
      interpolate?: boolean
    }) => void
  }
  approval?: {
    request: (req: {
      agent: unknown
      toolName: string
      callId?: string
      reason?: string
      signal?: AbortSignal
    }) => Promise<ApprovalOutcome>
  }
  get: (name: string) => unknown
}

export interface WebServer {
  register: (route: HttpRouteRegistration) => () => void
}
