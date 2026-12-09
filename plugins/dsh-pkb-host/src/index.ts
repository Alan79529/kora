import { type AsrConfig } from './asr.ts'
import { findProjectRoot } from './project-root.ts'
import { DEFAULT_DIGEST_BUDGET, PKB_POLICY } from './prompt.ts'
import { registerPkbRoutes } from './http.ts'
import { resolveSidecarBin, SidecarClient } from './sidecar.ts'
import { pkbTools } from './tools.ts'
import type { Context } from './types.ts'

export const name = 'dsh-pkb'
export const inject = ['tools', 'systemPrompt']

export type { AsrConfig } from './asr.ts'
export { handlePkbRequest } from './http.ts'

export interface Config {
  sidecarPath?: string
  digestBudget?: number
  projectRoot?: string
  asr?: AsrConfig
}

export function apply(ctx: Context, config: Config = {}): void {
  const projectRoot = config.projectRoot ?? findProjectRoot(process.cwd())
  const sidecar = new SidecarClient({
    bin: resolveSidecarBin(config.sidecarPath),
    projectRoot,
    dshHome: process.env.DSH_HOME,
  })

  let cachedDigest = 'PKB memory digest is loading.'
  const budget = config.digestBudget ?? DEFAULT_DIGEST_BUDGET

  const refreshDigest = (): void => {
    void sidecar
      .request('memory_digest', { budget_chars: budget })
      .then((result) => {
        const record = result as { text?: string }
        cachedDigest = record.text && record.text.length > 0 ? record.text : 'No active PKB memories.'
      })
      .catch((error: unknown) => {
        const message = error instanceof Error ? error.message : String(error)
        cachedDigest = `PKB memory digest unavailable: ${message}`
      })
  }

  refreshDigest()

  ctx.systemPrompt.section({
    name: 'pkb:memory',
    order: 120,
    text: () => {
      refreshDigest()
      return cachedDigest
    },
    interpolate: false,
  })
  ctx.systemPrompt.section({
    name: 'pkb:policy',
    order: 121,
    text: PKB_POLICY,
    interpolate: false,
  })

  for (const tool of pkbTools(ctx, sidecar, refreshDigest)) {
    ctx.tools.register(tool)
  }

  registerPkbRoutes(ctx, sidecar, {
    asr: config.asr,
    onMemoryChanged: refreshDigest,
  })

  ctx.effect(() => () => sidecar.dispose(), 'dsh-pkb: sidecar')
}
