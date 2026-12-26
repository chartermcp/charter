export const DOCS_TOKEN_KEY = 'charter.docs.token';
const TOKEN_EVENT = 'charter:docs-token';

let cachedRaw: string | null | undefined;
let cachedValue: DocsStoredToken | null = null;

export type DocsStoredToken = {
    token: string;
    name: string;
    email: string | null;
};

function canUseStorage(): boolean {
    return typeof window !== 'undefined' && typeof window.sessionStorage !== 'undefined';
}

function parseStored(raw: string): DocsStoredToken | null {
    const trimmed = raw.trim();
    if (trimmed === '') return null;

    if (trimmed.startsWith('{')) {
        try {
            const value = JSON.parse(trimmed) as Partial<DocsStoredToken>;
            if (typeof value.token === 'string' && value.token.trim() !== '') {
                return {
                    token: value.token,
                    name: typeof value.name === 'string' && value.name.trim() !== '' ? value.name : 'docs',
                    email: typeof value.email === 'string' && value.email.trim() !== '' ? value.email : null,
                };
            }
        } catch {
            return null;
        }
        return null;
    }

    return { token: trimmed, name: 'docs', email: null };
}

export function readDocsToken(): DocsStoredToken | null {
    if (!canUseStorage()) return null;
    const raw = window.sessionStorage.getItem(DOCS_TOKEN_KEY);
    if (raw === cachedRaw) return cachedValue;
    cachedRaw = raw;
    cachedValue = raw === null ? null : parseStored(raw);
    return cachedValue;
}

export function writeDocsToken(value: DocsStoredToken): void {
    if (!canUseStorage()) return;
    const raw = JSON.stringify({
        token: value.token,
        name: value.name,
        email: value.email,
    });
    window.sessionStorage.setItem(DOCS_TOKEN_KEY, raw);
    cachedRaw = raw;
    cachedValue = parseStored(raw);
    window.dispatchEvent(new Event(TOKEN_EVENT));
}

export function clearDocsToken(): void {
    if (!canUseStorage()) return;
    window.sessionStorage.removeItem(DOCS_TOKEN_KEY);
    cachedRaw = null;
    cachedValue = null;
    window.dispatchEvent(new Event(TOKEN_EVENT));
}

export function subscribeDocsToken(onStoreChange: () => void): () => void {
    if (typeof window === 'undefined') return () => undefined;
    window.addEventListener(TOKEN_EVENT, onStoreChange);
    return () => window.removeEventListener(TOKEN_EVENT, onStoreChange);
}

export function maskToken(token: string): string {
    if (token.length <= 10) return '••••••••';
    return `${token.slice(0, 8)}••••${token.slice(-4)}`;
}

export function tokenInitials(stored: DocsStoredToken): string {
    const source = stored.email?.split('@')[0] || stored.name;
    const parts = source.split(/[.\s_-]+/).filter(Boolean);
    if (parts.length >= 2) {
        return `${parts[0]?.[0] ?? ''}${parts[1]?.[0] ?? ''}`.toUpperCase();
    }
    return source.slice(0, 2).toUpperCase() || '•';
}

export function tokenDisplayName(stored: DocsStoredToken): string {
    if (stored.email) return stored.email;
    return stored.name;
}

export function csrfHeaders(): Record<string, string> {
    const headers: Record<string, string> = {
        Accept: 'application/json',
        'Content-Type': 'application/json',
        'X-Requested-With': 'XMLHttpRequest',
    };

    if (typeof document === 'undefined') return headers;

    const meta = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content;
    if (meta) {
        headers['X-CSRF-TOKEN'] = meta;
    }

    const cookie = document.cookie
        .split(';')
        .map((part) => part.trim())
        .find((part) => part.startsWith('XSRF-TOKEN='));

    if (cookie) {
        const raw = cookie.slice('XSRF-TOKEN='.length);
        try {
            headers['X-XSRF-TOKEN'] = decodeURIComponent(raw);
        } catch {
            headers['X-XSRF-TOKEN'] = raw;
        }
    }

    return headers;
}

export function hasSessionHint(): boolean {
    if (typeof document === 'undefined') return false;
    if (document.querySelector('meta[name="csrf-token"]')) return true;
    return document.cookie.split(';').some((part) => {
        const name = part.trim().split('=')[0];
        return name === 'XSRF-TOKEN' || name === 'charter_session';
    });
}
