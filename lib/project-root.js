import { existsSync } from 'node:fs';
import path from 'node:path';
/**
 * Resolve the project root the same way DSH agent-instructions does:
 * walk ancestors until a `.git` file or directory is found; otherwise use cwd.
 */
export function findProjectRoot(cwd) {
    const start = path.resolve(cwd);
    let current = start;
    for (;;) {
        if (existsSync(path.join(current, '.git'))) {
            return current;
        }
        const parent = path.dirname(current);
        if (parent === current) {
            return start;
        }
        current = parent;
    }
}
