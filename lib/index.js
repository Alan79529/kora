import { findProjectRoot } from "./project-root.js";
import { DEFAULT_DIGEST_BUDGET, PKB_POLICY } from "./prompt.js";
import { registerPkbRoutes } from "./http.js";
import { resolveSidecarBin, SidecarClient } from "./sidecar.js";
import { pkbTools } from "./tools.js";
export const name = 'dsh-pkb';
export const inject = ['tools', 'systemPrompt'];
export function apply(ctx, config = {}) {
    const projectRoot = config.projectRoot ?? findProjectRoot(process.cwd());
    const sidecar = new SidecarClient({
        bin: resolveSidecarBin(config.sidecarPath),
        projectRoot,
        dshHome: process.env.DSH_HOME,
    });
    let cachedDigest = 'PKB memory digest is loading.';
    const budget = config.digestBudget ?? DEFAULT_DIGEST_BUDGET;
    const refreshDigest = () => {
        void sidecar
            .request('memory_digest', { budget_chars: budget })
            .then((result) => {
            const record = result;
            cachedDigest = record.text && record.text.length > 0 ? record.text : 'No active PKB memories.';
        })
            .catch((error) => {
            const message = error instanceof Error ? error.message : String(error);
            cachedDigest = `PKB memory digest unavailable: ${message}`;
        });
    };
    refreshDigest();
    ctx.systemPrompt.section({
        name: 'pkb:memory',
        order: 120,
        text: () => {
            refreshDigest();
            return cachedDigest;
        },
        interpolate: false,
    });
    ctx.systemPrompt.section({
        name: 'pkb:policy',
        order: 121,
        text: PKB_POLICY,
        interpolate: false,
    });
    for (const tool of pkbTools(ctx, sidecar, refreshDigest)) {
        ctx.tools.register(tool);
    }
    registerPkbRoutes(ctx, sidecar);
    ctx.effect(() => () => sidecar.dispose(), 'dsh-pkb: sidecar');
}
