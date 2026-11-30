import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
export class SidecarError extends Error {
    cause;
    constructor(message, cause) {
        super(message);
        this.cause = cause;
        this.name = 'SidecarError';
    }
}
const RPC_TIMEOUT_MS = 30_000;
export class SidecarClient {
    options;
    child;
    buffer = '';
    nextId = 1;
    pending = new Map();
    constructor(options) {
        this.options = options;
    }
    async request(method, params = {}) {
        const child = this.ensure();
        const id = this.nextId;
        this.nextId += 1;
        const payload = JSON.stringify({ jsonrpc: '2.0', id, method, params });
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => {
                this.pending.delete(id);
                reject(new SidecarError(`sidecar ${method} timed out`));
            }, RPC_TIMEOUT_MS);
            this.pending.set(id, {
                resolve: (value) => {
                    clearTimeout(timer);
                    resolve(value);
                },
                reject: (error) => {
                    clearTimeout(timer);
                    reject(error);
                },
            });
            child.stdin.write(`${payload}\n`, (error) => {
                if (error) {
                    this.pending.delete(id);
                    clearTimeout(timer);
                    reject(new SidecarError(`failed to write ${method} to sidecar`, error));
                }
            });
        });
    }
    dispose() {
        for (const [, pending] of this.pending) {
            pending.reject(new SidecarError('sidecar disposed'));
        }
        this.pending.clear();
        if (!this.child) {
            return;
        }
        this.child.stdout.removeAllListeners();
        this.child.stderr.removeAllListeners();
        this.child.removeAllListeners();
        if (!this.child.killed) {
            this.child.stdin.end();
            this.child.kill();
        }
        this.child = undefined;
    }
    ensure() {
        if (this.child && !this.child.killed) {
            return this.child;
        }
        const env = {
            ...process.env,
            PKB_PROJECT_ROOT: this.options.projectRoot,
        };
        if (this.options.dshHome) {
            env.DSH_HOME = this.options.dshHome;
        }
        const child = spawn(this.options.bin, [], {
            env,
            stdio: ['pipe', 'pipe', 'pipe'],
            windowsHide: true,
        });
        child.stdout.setEncoding('utf8');
        child.stderr.setEncoding('utf8');
        child.stdout.on('data', (chunk) => this.onData(chunk));
        child.stderr.on('data', (chunk) => {
            const text = chunk.trim();
            if (text) {
                console.error(`[pkb-sidecar] ${text}`);
            }
        });
        child.on('error', (error) => {
            this.failAll(new SidecarError(`failed to spawn ${this.options.bin}`, error));
        });
        child.on('exit', (code, signal) => {
            this.failAll(new SidecarError(`sidecar exited (code=${code}, signal=${signal})`));
            this.child = undefined;
        });
        this.child = child;
        return child;
    }
    onData(chunk) {
        this.buffer += chunk;
        let newline = this.buffer.indexOf('\n');
        while (newline >= 0) {
            const line = this.buffer.slice(0, newline).trim();
            this.buffer = this.buffer.slice(newline + 1);
            if (line) {
                this.onLine(line);
            }
            newline = this.buffer.indexOf('\n');
        }
    }
    onLine(line) {
        let parsed;
        try {
            parsed = JSON.parse(line);
        }
        catch (error) {
            this.failAll(new SidecarError(`invalid sidecar json: ${line}`, error));
            return;
        }
        if (typeof parsed.id !== 'number') {
            return;
        }
        const pending = this.pending.get(parsed.id);
        if (!pending) {
            return;
        }
        this.pending.delete(parsed.id);
        if (parsed.error) {
            pending.reject(new SidecarError(parsed.error.message ?? 'sidecar error'));
            return;
        }
        pending.resolve(parsed.result);
    }
    failAll(error) {
        for (const [, pending] of this.pending) {
            pending.reject(error);
        }
        this.pending.clear();
    }
}
export function resolveSidecarBin(configured) {
    if (configured && configured.length > 0) {
        return configured;
    }
    if (process.env.PKB_SIDECAR) {
        return process.env.PKB_SIDECAR;
    }
    const here = path.dirname(fileURLToPath(import.meta.url));
    const names = process.platform === 'win32' ? ['pkb-sidecar.exe', 'pkb-sidecar'] : ['pkb-sidecar'];
    let dir = here;
    for (;;) {
        for (const profile of ['debug', 'release']) {
            for (const name of names) {
                const candidate = path.join(dir, 'target', profile, name);
                if (existsSync(candidate)) {
                    return candidate;
                }
            }
        }
        const parent = path.dirname(dir);
        if (parent === dir) {
            break;
        }
        dir = parent;
    }
    return process.platform === 'win32' ? 'pkb-sidecar.exe' : 'pkb-sidecar';
}
