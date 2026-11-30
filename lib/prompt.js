export const PKB_POLICY = [
    'PKB policy:',
    '- Before editing files, read the pkb:memory digest and honor pinned preferences.',
    '- For project facts, call pkb_search / pkb_read / pkb_list before searching the web.',
    '- When a memory item actually constrained the answer, tell the user in one sentence.',
    '- Do not dump the whole knowledge base into context. Search, then read only what you need.',
].join('\n');
export const DEFAULT_DIGEST_BUDGET = 2000;
