import { spawn, type ChildProcess } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import pg from 'pg';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../../../..');
const FIXTURES = join(ROOT, 'tests/e2e/fixtures');
const PTY = join(dirname(fileURLToPath(import.meta.url)), 'run_pty.py');
const PASSWORD = 'password1';

let nextDb = 1;

export interface CliResult {
    status: number;
    stdout: string;
    stderr: string;
}

export interface WorldOptions {
    disableConsole?: boolean;
    env?: Record<string, string>;
}

export class World {
    readonly origin: string;
    readonly password = PASSWORD;
    private readonly dbName: string;
    private readonly adminUrl: string;
    private readonly workdir: string;
    private readonly env: NodeJS.ProcessEnv;
    private serveProcess: ChildProcess | null = null;

    private constructor(
        origin: string,
        dbName: string,
        adminUrl: string,
        workdir: string,
        env: NodeJS.ProcessEnv,
    ) {
        this.origin = origin;
        this.dbName = dbName;
        this.adminUrl = adminUrl;
        this.workdir = workdir;
        this.env = env;
    }

    static async fresh(options: WorldOptions = {}): Promise<World> {
        assertFrontendBuilt();
        const adminUrl = databaseUrl();
        const dbName = `charter_e2e_console_${process.pid}_${nextDb++}`;
        await withClient(adminUrl, async (client) => {
            await client.query(`CREATE DATABASE ${dbName}`);
        });

        const workdir = mkdtempSync(join(tmpdir(), 'charter-console-e2e-'));
        installFrontend(workdir);

        const port = await freePort();
        const origin = `http://127.0.0.1:${port}`;
        const env = childEnv({
            databaseUrl: replaceDatabase(adminUrl, dbName),
            origin,
            port,
            disableConsole: options.disableConsole === true,
            extra: options.env ?? {},
        });

        return new World(origin, dbName, adminUrl, workdir, env);
    }

    async importFixture(): Promise<void> {
        await this.importConfig('charter.toml');
    }

    async importConfig(file: string): Promise<void> {
        const output = await this.cli(['config:import', '--path', join(FIXTURES, file), '--apply']);
        this.assertSuccess(output, 'config:import');
    }

    /** Store a record directly, so it can hold values the signed-in role is not allowed to read. */
    async insertRecord(resource: string, data: object): Promise<string> {
        const id = randomUUID();
        await withClient(replaceDatabase(this.adminUrl, this.dbName), async (client) => {
            await client.query(
                `INSERT INTO ${client.escapeIdentifier(resource)} (id, data, created_at, updated_at) VALUES ($1, $2, now(), now())`,
                [id, JSON.stringify(data)],
            );
        });
        return id;
    }

    /** What is stored for a record, whatever any role may read. */
    async recordData(resource: string, id: string): Promise<Record<string, unknown>> {
        let data: Record<string, unknown> = {};
        await withClient(replaceDatabase(this.adminUrl, this.dbName), async (client) => {
            const { rows } = await client.query<{ data: Record<string, unknown> }>(
                `SELECT data FROM ${client.escapeIdentifier(resource)} WHERE id = $1`,
                [id],
            );
            data = rows[0].data;
        });
        return data;
    }

    async createUser(name: string, email: string, roles: string[]): Promise<void> {
        const listed = await this.cli(['roles:list']);
        this.assertSuccess(listed, 'roles:list');
        const noRoles = listed.stdout.includes('No roles found') || listed.stderr.includes('No roles found');
        const stdin = `${this.password}\n${this.password}\n${noRoles ? 'n\n' : '\n'}y\n`;
        const created = await this.cli(['users:create', name, email], stdin);
        this.assertSuccess(created, 'users:create');

        if (roles.length === 0) {
            return;
        }

        const users = await this.cli(['users:list']);
        this.assertSuccess(users, 'users:list');
        const userId = idFromList(users.stdout, email);
        const roleList = await this.cli(['roles:list']);
        this.assertSuccess(roleList, 'roles:list');
        for (const role of roles) {
            const roleId = idFromList(roleList.stdout, role);
            const assigned = await this.cli(['roles:assign', roleId, userId, '-n']);
            this.assertSuccess(assigned, 'roles:assign');
        }
    }

    async serve(): Promise<void> {
        if (this.serveProcess) {
            return;
        }

        const child = spawn(binary(), ['serve'], {
            cwd: this.workdir,
            env: this.env,
            stdio: ['ignore', 'pipe', 'pipe'],
        });
        child.stdout?.resume();
        child.stderr?.resume();
        this.serveProcess = child;
        await this.waitUntilUp();
    }

    async migrateAndSeed(): Promise<void> {
        this.assertSuccess(await this.cli(['migrate', '-n'], undefined, 60_000), 'migrate');
        this.assertSuccess(await this.cli(['db:seed', '-n'], undefined, 180_000), 'db:seed');
    }

    async cli(args: string[], stdin?: string, timeoutMs = 30_000): Promise<CliResult> {
        if (stdin !== undefined) {
            return this.cliWithPty(args, stdin);
        }

        return await new Promise((resolve, reject) => {
            const child = spawn(binary(), args, {
                cwd: this.workdir,
                env: this.env,
                stdio: ['ignore', 'pipe', 'pipe'],
            });
            let stdout = '';
            let stderr = '';
            child.stdout?.on('data', (chunk: Buffer) => {
                stdout += chunk.toString();
            });
            child.stderr?.on('data', (chunk: Buffer) => {
                stderr += chunk.toString();
            });
            const timer = setTimeout(() => {
                child.kill('SIGKILL');
                reject(new Error(`charter ${args.join(' ')} timed out`));
            }, timeoutMs);
            child.on('error', (error) => {
                clearTimeout(timer);
                reject(error);
            });
            child.on('close', (status) => {
                clearTimeout(timer);
                resolve({ status: status ?? 1, stdout, stderr });
            });
        });
    }

    async close(): Promise<void> {
        if (this.serveProcess) {
            this.serveProcess.kill('SIGTERM');
            await waitForExit(this.serveProcess, 2_000);
            this.serveProcess = null;
        }

        try {
            await withClient(this.adminUrl, async (client) => {
                await client.query(`DROP DATABASE IF EXISTS ${this.dbName} WITH (FORCE)`);
            });
        } catch {
            // Teardown is best-effort after the test has already finished.
        }

        rmSync(this.workdir, { recursive: true, force: true });
    }

    private async cliWithPty(args: string[], stdin: string): Promise<CliResult> {
        return await new Promise((resolve, reject) => {
            const child = spawn('python3', [PTY, '30', binary(), ...args], {
                cwd: this.workdir,
                env: this.env,
                stdio: ['pipe', 'pipe', 'pipe'],
            });
            let stdout = '';
            let stderr = '';
            child.stdout?.on('data', (chunk: Buffer) => {
                stdout += chunk.toString();
            });
            child.stderr?.on('data', (chunk: Buffer) => {
                stderr += chunk.toString();
            });
            child.stdin?.end(stdin);
            child.on('error', reject);
            child.on('close', (status) => {
                resolve({ status: status ?? 1, stdout, stderr: stderr || stdout });
            });
        });
    }

    private assertSuccess(output: CliResult, label: string): void {
        if (output.status !== 0) {
            throw new Error(
                `${label} exited ${output.status}\nstdout:\n${output.stdout}\nstderr:\n${output.stderr}`,
            );
        }
    }

    private async waitUntilUp(): Promise<void> {
        const deadline = Date.now() + 30_000;
        while (Date.now() < deadline) {
            if (this.serveProcess?.exitCode !== null && this.serveProcess?.exitCode !== undefined) {
                throw new Error(`charter serve exited ${this.serveProcess.exitCode} before GET /up succeeded`);
            }
            try {
                const response = await fetch(`${this.origin}/up`);
                if (response.ok) {
                    return;
                }
            } catch {
                // Server is still booting.
            }
            await sleep(50);
        }
        throw new Error(`GET ${this.origin}/up did not succeed within 30s`);
    }
}

export function idFromList(output: string, needle: string): string {
    for (const line of output.split('\n')) {
        if (!line.includes(needle)) {
            continue;
        }
        const id = uuidIn(line);
        if (id) {
            return id;
        }
    }
    throw new Error(`no id for \`${needle}\` in:\n${output}`);
}

function installFrontend(workdir: string): void {
    mkdirSync(join(workdir, 'resources'), { recursive: true });
    mkdirSync(join(workdir, 'storage', 'app'), { recursive: true });
    mkdirSync(join(workdir, 'storage', 'logs'), { recursive: true });
    symlinkSync(join(ROOT, 'resources', 'views'), join(workdir, 'resources', 'views'));
    symlinkSync(join(ROOT, 'public'), join(workdir, 'public'));
}

function assertFrontendBuilt(): void {
    const manifest = join(ROOT, 'public', 'build', 'manifest.json');
    if (!existsSync(manifest)) {
        throw new Error('public/build/manifest.json is missing; run `npm run build` before console e2e');
    }
}

function binary(): string {
    if (process.env.CHARTER_BIN && process.env.CHARTER_BIN.trim() !== '') {
        return process.env.CHARTER_BIN;
    }
    const debug = join(ROOT, 'target', 'debug', 'charter');
    if (existsSync(debug)) {
        return debug;
    }
    throw new Error('charter binary not found; run `cargo build` or set CHARTER_BIN');
}

function childEnv(input: {
    databaseUrl: string;
    origin: string;
    port: number;
    disableConsole: boolean;
    extra: Record<string, string>;
}): NodeJS.ProcessEnv {
    const env: NodeJS.ProcessEnv = {};
    for (const key of ['PATH', 'HOME', 'USER', 'LOGNAME', 'LANG', 'LC_ALL', 'LC_CTYPE', 'TMPDIR', 'TMP', 'TEMP', 'TZ']) {
        if (process.env[key]) {
            env[key] = process.env[key];
        }
    }

    Object.assign(env, {
        APP_ENV: 'local',
        APP_KEY: generateAppKey(),
        APP_DEBUG: 'false',
        APP_URL: input.origin,
        DATABASE_URL: input.databaseUrl,
        DB_CONNECTION: 'postgres',
        CHARTER_AUTO_MIGRATE: 'true',
        CHARTER_ALLOW_SIGNUP: 'false',
        CHARTER_AUTH_MODE: 'password',
        CHARTER_LICENSE: '',
        CHARTER_DISABLE_CONSOLE: input.disableConsole ? 'true' : 'false',
        QUEUE_CONNECTION: 'sync',
        CACHE_STORE: 'database',
        SESSION_DRIVER: 'database',
        OTEL_SDK_DISABLED: 'true',
        SERVER_HOST: '127.0.0.1',
        SERVER_PORT: String(input.port),
        BCRYPT_ROUNDS: '4',
        LOG_LEVEL: 'error',
        LOG_CHANNEL: 'stderr',
        MAIL_MAILER: 'log',
        INERTIA_SSR: 'false',
        BROADCAST_CONNECTION: 'log',
        FILESYSTEM_DISK: 'local',
        TERM: 'xterm',
        ...input.extra,
    });

    return env;
}

function generateAppKey(): string {
    return `base64:${randomBytes(32).toString('base64')}`;
}

function databaseUrl(): string {
    if (process.env.DATABASE_URL && process.env.DATABASE_URL.trim() !== '') {
        return process.env.DATABASE_URL;
    }

    const dotenv = join(ROOT, '.env');
    if (existsSync(dotenv)) {
        for (const line of readFileSync(dotenv, 'utf8').split('\n')) {
            const trimmed = line.trim();
            if (trimmed === '' || trimmed.startsWith('#')) {
                continue;
            }
            const raw = trimmed.startsWith('export ') ? trimmed.slice(7) : trimmed;
            const split = raw.indexOf('=');
            if (split === -1) {
                continue;
            }
            if (raw.slice(0, split).trim() !== 'DATABASE_URL') {
                continue;
            }
            const value = unquote(raw.slice(split + 1).trim());
            if (value !== '') {
                return value;
            }
        }
    }

    throw new Error('DATABASE_URL is missing; set it in the environment or the repo `.env`');
}

function unquote(value: string): string {
    if (
        value.length >= 2 &&
        ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'")))
    ) {
        return value.slice(1, -1);
    }
    return value;
}

function replaceDatabase(url: string, name: string): string {
    const [withoutQuery, query] = url.split('?');
    const slash = withoutQuery.lastIndexOf('/');
    if (slash === -1) {
        throw new Error(`DATABASE_URL is missing a database name: ${url}`);
    }
    const replaced = `${withoutQuery.slice(0, slash + 1)}${name}`;
    return query ? `${replaced}?${query}` : replaced;
}

async function withClient(url: string, run: (client: pg.Client) => Promise<void>): Promise<void> {
    const client = new pg.Client({ connectionString: url });
    await client.connect();
    try {
        await run(client);
    } finally {
        await client.end();
    }
}

async function freePort(): Promise<number> {
    return await new Promise((resolve, reject) => {
        const server = createServer();
        server.listen(0, '127.0.0.1', () => {
            const address = server.address();
            if (!address || typeof address === 'string') {
                server.close();
                reject(new Error('could not reserve a free port'));
                return;
            }
            const port = address.port;
            server.close((error) => {
                if (error) {
                    reject(error);
                    return;
                }
                resolve(port);
            });
        });
        server.on('error', reject);
    });
}

function uuidIn(line: string): string | undefined {
    for (const token of line.split(/\s+/)) {
        const cleaned = token.replace(/^[^0-9a-fA-F-]+|[^0-9a-fA-F-]+$/g, '');
        if (cleaned.length === 36 && cleaned.split('-').length === 5) {
            return cleaned;
        }
    }
    return undefined;
}

function sleep(ms: number): Promise<void> {
    return new Promise((resolve) => {
        setTimeout(resolve, ms);
    });
}

async function waitForExit(child: ChildProcess, timeoutMs: number): Promise<void> {
    if (child.exitCode !== null) {
        return;
    }
    await Promise.race([
        new Promise<void>((resolve) => {
            child.once('exit', () => resolve());
        }),
        sleep(timeoutMs).then(() => {
            child.kill('SIGKILL');
        }),
    ]);
}
