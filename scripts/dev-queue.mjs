import { spawn } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';

function queueConnection() {
    if (process.env.QUEUE_CONNECTION) {
        return process.env.QUEUE_CONNECTION.trim().toLowerCase();
    }

    if (!existsSync('.env')) {
        return 'database';
    }

    for (const line of readFileSync('.env', 'utf8').split('\n')) {
        const trimmed = line.trim();
        if (!trimmed || trimmed.startsWith('#')) {
            continue;
        }
        const assignment = trimmed.startsWith('export ') ? trimmed.slice(7) : trimmed;
        const separator = assignment.indexOf('=');
        if (separator === -1 || assignment.slice(0, separator).trim() !== 'QUEUE_CONNECTION') {
            continue;
        }
        let value = assignment.slice(separator + 1).trim();
        if ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'"))) {
            value = value.slice(1, -1);
        }
        return value.toLowerCase();
    }

    return 'database';
}

function stayAlive() {
    const timer = setInterval(() => {}, 1 << 30);
    const stop = () => {
        clearInterval(timer);
        process.exit(0);
    };
    process.on('SIGINT', stop);
    process.on('SIGTERM', stop);
}

const connection = queueConnection();
if (connection === 'sync' || connection === 'discard') {
    console.log(`dev:queue skipped: QUEUE_CONNECTION=${connection}`);
    stayAlive();
} else {
    const nodemon = spawn(
        'nodemon',
        [
            '--watch',
            'src',
            '--watch',
            'database/migrations',
            '--watch',
            'database/schema',
            '--watch',
            'Cargo.toml',
            '--watch',
            'Cargo.lock',
            '--watch',
            '.env',
            '--ext',
            'rs,sql,toml,lock,env',
            '--delay',
            '300ms',
            '--signal',
            'SIGTERM',
            '--exec',
            'cargo run --quiet -- queue:work',
        ],
        { stdio: 'inherit' },
    );
    nodemon.on('exit', (code, signal) => {
        if (signal) {
            process.kill(process.pid, signal);
            return;
        }
        process.exit(code ?? 1);
    });
}
