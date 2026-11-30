function jsonText(value) {
    return [{ type: 'text', text: JSON.stringify(value) }];
}
function asRecord(value) {
    if (value && typeof value === 'object' && !Array.isArray(value)) {
        return value;
    }
    return {};
}
function stringArg(args, key) {
    const value = args[key];
    return typeof value === 'string' ? value : undefined;
}
async function requestApproval(ctx, exec) {
    const approval = ctx.approval ?? ctx.get('approval');
    if (!approval) {
        return 'unavailable';
    }
    if (!exec.agent) {
        return 'unavailable';
    }
    return approval.request({
        agent: exec.agent,
        toolName: 'pkb_remember',
        callId: exec.callId,
        reason: 'Write a durable PKB memory row',
        signal: exec.signal,
    });
}
export function pkbTools(ctx, sidecar, onMemoryChanged) {
    return [
        {
            name: 'pkb_search',
            description: 'Search the personal knowledge base with BM25. Use this before web search for project facts.',
            parameters: {
                query: { type: 'string', required: true, description: 'Keyword query' },
            },
            output: {
                schema: { type: 'object', additionalProperties: true },
                render: (_args, value) => jsonText(value),
            },
            async execute(args) {
                const query = stringArg(args, 'query');
                if (!query) {
                    return { ok: false, error: 'query is required' };
                }
                return sidecar.request('search', { query });
            },
        },
        {
            name: 'pkb_read',
            description: 'Read a knowledge file from the PKB vault by relative path returned from pkb_search or pkb_list.',
            parameters: {
                path: { type: 'string', required: true, description: 'Vault-relative path, e.g. notes/budget.md' },
            },
            output: {
                schema: { type: 'object', additionalProperties: true },
                render: (_args, value) => jsonText(value),
            },
            async execute(args) {
                const filePath = stringArg(args, 'path');
                if (!filePath) {
                    return { ok: false, error: 'path is required' };
                }
                return sidecar.request('read', { path: filePath });
            },
        },
        {
            name: 'pkb_list',
            description: 'List knowledge documents in the current PKB vault.',
            parameters: {},
            output: {
                schema: { type: 'object', additionalProperties: true },
                render: (_args, value) => jsonText(value),
            },
            async execute() {
                return sidecar.request('list_documents', {});
            },
        },
        {
            name: 'pkb_remember',
            description: 'Store a durable preference or short constraint in PKB memory. Requires user approval. Default scope is global for preferences.',
            parameters: {
                text: { type: 'string', required: true, description: 'Memory text' },
                scope: {
                    type: 'string',
                    enum: ['global', 'project'],
                    description: 'global for preferences; project for this repository',
                },
                source: { type: 'string', description: 'Origin label, default chat' },
            },
            output: {
                schema: { type: 'object', additionalProperties: true },
                render: (_args, value) => jsonText(value),
            },
            async execute(args, exec) {
                const text = stringArg(args, 'text');
                if (!text) {
                    return { ok: false, error: 'text is required' };
                }
                const outcome = await requestApproval(ctx, exec);
                if (outcome !== 'allowed-once') {
                    return { ok: false, error: `memory write ${outcome}` };
                }
                const result = await sidecar.request('remember', {
                    text,
                    scope: stringArg(args, 'scope') ?? 'global',
                    source: stringArg(args, 'source') ?? 'chat',
                });
                onMemoryChanged();
                return asRecord(result);
            },
        },
    ];
}
