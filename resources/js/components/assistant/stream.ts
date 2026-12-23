export interface SseEvent {
    event: string;
    data: string;
}

/** How long a stop may wait on the server before the stream is closed anyway. */
export const STOP_TIMEOUT = 3000;

export function csrfHeaders(): Record<string, string> {
    const headers: Record<string, string> = {
        Accept: 'text/event-stream',
        'Content-Type': 'application/json',
        'X-Requested-With': 'XMLHttpRequest',
    };

    if (typeof document === 'undefined') {
        return headers;
    }

    const cookie = document.cookie
        .split(';')
        .map((part) => part.trim())
        .find((part) => part.startsWith('XSRF-TOKEN='));

    if (cookie) {
        try {
            headers['X-XSRF-TOKEN'] = decodeURIComponent(cookie.slice('XSRF-TOKEN='.length));
        } catch {
            headers['X-XSRF-TOKEN'] = cookie.slice('XSRF-TOKEN='.length);
        }
    }

    const meta = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content;
    if (meta) {
        headers['X-CSRF-TOKEN'] = meta;
    }

    return headers;
}

function parseBlock(block: string): SseEvent | null {
    let event = '';
    const data: string[] = [];

    for (const line of block.split(/\r\n|\r|\n/)) {
        if (line === '' || line.startsWith(':')) {
            continue;
        }
        const colon = line.indexOf(':');
        const field = colon === -1 ? line : line.slice(0, colon);
        let value = colon === -1 ? '' : line.slice(colon + 1);
        if (value.startsWith(' ')) {
            value = value.slice(1);
        }
        if (field === 'event') {
            event = value;
        } else if (field === 'data') {
            data.push(value);
        }
    }

    if (!event && data.length === 0) {
        return null;
    }

    return { event: event || 'message', data: data.join('\n') };
}

export async function readSseStream(
    body: ReadableStream<Uint8Array>,
    onEvent: (event: SseEvent) => void,
): Promise<void> {
    const reader = body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';

    const flush = (final: boolean) => {
        const separator = /\r?\n\r?\n|\r\r/;
        let match = separator.exec(buffer);
        while (match) {
            const block = buffer.slice(0, match.index);
            buffer = buffer.slice(match.index + match[0].length);
            const parsed = parseBlock(block);
            if (parsed) {
                onEvent(parsed);
            }
            match = separator.exec(buffer);
        }
        if (final && buffer.trim() !== '') {
            const parsed = parseBlock(buffer);
            buffer = '';
            if (parsed) {
                onEvent(parsed);
            }
        }
    };

    for (;;) {
        const { done, value } = await reader.read();
        if (done) {
            buffer += decoder.decode();
            flush(true);
            return;
        }
        buffer += decoder.decode(value, { stream: true });
        flush(false);
    }
}

export function parseJson(data: string): Record<string, unknown> | null {
    if (!data.trim()) {
        return null;
    }
    try {
        const value: unknown = JSON.parse(data);
        if (value && typeof value === 'object' && !Array.isArray(value)) {
            return value as Record<string, unknown>;
        }
        if (typeof value === 'string') {
            return { message: value };
        }
    } catch {
        return { message: data };
    }
    return null;
}

export function asRecord(value: unknown): Record<string, unknown> | null {
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

export function redactSecrets(text: string): string {
    return text
        .replace(/\b(?:sk|pk|rk|xai|ghp|gho)-[A-Za-z0-9_-]{6,}/g, '[redacted]')
        .replace(/\bAIza[0-9A-Za-z_-]{10,}/g, '[redacted]')
        .replace(/\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi, 'Bearer [redacted]')
        .replace(/((?:api[_-]?key|secret|token|authorization)["']?\s*[:=]\s*["']?)[^\s"',}]+/gi, '$1[redacted]')
        .replace(/\b[A-Za-z0-9_-]{40,}\b/g, '[redacted]');
}

function firstString(record: Record<string, unknown>, keys: string[]): string | null {
    for (const key of keys) {
        const value = record[key];
        if (typeof value === 'string' && value.trim() !== '') {
            return value;
        }
    }
    return null;
}

export function errorMessageFromPayload(payload: Record<string, unknown> | null, fallback: string): string {
    if (!payload) {
        return fallback;
    }

    let message = firstString(payload, ['message', 'errorText', 'detail']);
    const error = payload.error;
    if (!message && typeof error === 'string') {
        message = error;
    }
    const nestedError = asRecord(error);
    if (!message && nestedError) {
        message = firstString(nestedError, ['message', 'errorText']);
    }

    const errors = asRecord(payload.errors);
    if (!message && errors) {
        for (const value of Object.values(errors)) {
            if (typeof value === 'string' && value.trim() !== '') {
                message = value;
                break;
            }
            if (Array.isArray(value) && typeof value[0] === 'string') {
                message = value[0];
                break;
            }
        }
    }

    if (!message) {
        return fallback;
    }

    const clean = redactSecrets(message.trim());
    return clean.length > 300 ? `${clean.slice(0, 300)}…` : clean;
}

/**
 * Record that the reader stopped a run. Closing the stream looks the same as a lost connection, so
 * without this the run reopens as failed.
 */
export async function recordStop(conversationUrl: string, runId: string): Promise<void> {
    try {
        await fetch(`${conversationUrl}/stopped-runs`, {
            method: 'POST',
            credentials: 'same-origin',
            headers: { ...csrfHeaders(), Accept: 'application/json' },
            keepalive: true,
            signal: AbortSignal.timeout(STOP_TIMEOUT),
            body: JSON.stringify({ run_id: runId }),
        });
    } catch {
        // The run still has to stop when this cannot be saved.
    }
}

export async function errorMessageFromResponse(response: Response): Promise<string> {
    const fallback =
        response.status === 419 || response.headers.get('x-csrf-error')
            ? 'Your session expired. Reload the page and try again.'
            : response.status === 401 || response.status === 403
              ? "You don't have permission to use Assistant."
              : response.status === 404
                ? 'That conversation could not be found.'
                : response.status === 422
                  ? 'The message could not be sent. Check your selection and try again.'
                  : response.status === 429
                    ? 'Assistant is receiving too many requests. Try again shortly.'
                    : 'Assistant could not complete this request. Try again.';

    const contentType = response.headers.get('content-type') ?? '';
    try {
        const text = await response.text();
        if (contentType.includes('json') || text.trim().startsWith('{')) {
            return errorMessageFromPayload(parseJson(text), fallback);
        }
    } catch {
        return fallback;
    }
    return fallback;
}
