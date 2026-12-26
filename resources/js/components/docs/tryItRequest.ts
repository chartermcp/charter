import { pathParameterNames, resourceNameFromPath, SENSITIVE_MASK } from './docsMeta';
import type { DocsAction, DocsField } from './types';

export type TryItFilterValue = {
    field: string;
    operator: string;
    value: string;
};

export type TryItListState = {
    limit: string;
    offset: string;
    sort: string;
    filters: TryItFilterValue[];
};

export type BuiltTryItRequest = {
    method: string;
    url: string;
    path: string;
    query: Record<string, string>;
    headers: Record<string, string>;
    body: unknown;
    preview: string;
};

export class TryItBuildError extends Error {}

const NULL_OPERATORS = new Set(['is_null', 'is_not_null']);

export function interpolatePath(path: string, params: Record<string, string>): string {
    return path.replace(/\{([^}]+)\}/g, (_, name: string) => {
        const value = params[name]?.trim() ?? '';
        if (value === '') {
            throw new TryItBuildError(`Enter ${name} to send this request.`);
        }
        return encodeURIComponent(value);
    });
}

export function coerceFieldValue(field: DocsField, raw: string): unknown {
    const value = raw.trim();
    if (field.sensitive && (value === SENSITIVE_MASK || raw === SENSITIVE_MASK)) {
        throw new TryItBuildError(`Send the plaintext value for ${field.name}. Charter refuses the mask.`);
    }

    const kind = field.type.toLowerCase();
    if (kind === 'boolean') {
        if (value === 'true') return true;
        if (value === 'false') return false;
        throw new TryItBuildError(`${field.name} must be true or false.`);
    }
    if (kind === 'number' || kind === 'integer') {
        const parsed = Number(value);
        if (!Number.isFinite(parsed)) {
            throw new TryItBuildError(`${field.name} must be a number.`);
        }
        return parsed;
    }
    if (kind === 'json' || kind.startsWith('object') || kind.startsWith('array')) {
        try {
            return JSON.parse(raw) as unknown;
        } catch {
            throw new TryItBuildError(`${field.name} must be valid JSON.`);
        }
    }
    return raw;
}

export function buildTryItRequest({
    action,
    fields,
    values,
    pathParams,
    list,
    token,
    origin,
}: {
    action: DocsAction;
    fields: DocsField[];
    values: Record<string, string>;
    pathParams: Record<string, string>;
    list: TryItListState | null;
    token: string | null;
    origin: string;
}): BuiltTryItRequest {
    const method = action.method.toUpperCase();
    const path = interpolatePath(action.path, pathParams);
    const query: Record<string, string> = {};

    if (action.id === 'list' && list) {
        if (list.limit.trim() !== '') query._limit = list.limit.trim();
        if (list.offset.trim() !== '' && list.offset.trim() !== '0') query._offset = list.offset.trim();
        if (list.sort.trim() !== '') query._sort = list.sort.trim();
        for (const filter of list.filters) {
            if (!filter.field || !filter.operator) continue;
            const key = filter.operator === 'eq' ? filter.field : `${filter.field}__${filter.operator}`;
            query[key] = NULL_OPERATORS.has(filter.operator) ? 'true' : filter.value;
        }
    }

    const search = new URLSearchParams(query).toString();
    const url = `${origin}${path}${search ? `?${search}` : ''}`;
    const headers: Record<string, string> = {
        Accept: action.path.startsWith('/v1') ? 'application/vnd.api+json' : 'application/json',
    };
    if (token) {
        headers.Authorization = `Bearer ${token}`;
    }

    let body: unknown = null;
    if (['POST', 'PUT', 'PATCH'].includes(method)) {
        body = buildBody(action, fields, values, pathParams);
        headers['Content-Type'] = action.path.startsWith('/v1/') ? 'application/vnd.api+json' : 'application/json';
    }

    return {
        method,
        url,
        path: `${path}${search ? `?${search}` : ''}`,
        query,
        headers,
        body,
        preview: previewRequest(method, path, query, headers, body, action),
    };
}

function buildBody(
    action: DocsAction,
    fields: DocsField[],
    values: Record<string, string>,
    pathParams: Record<string, string>,
): unknown {
    const jsonApi = action.path.startsWith('/v1/');
    const attributes: Record<string, unknown> = {};

    for (const field of fields) {
        const raw = values[field.name] ?? '';
        const empty = raw.trim() === '';
        if (empty) {
            if (field.required && action.method.toUpperCase() !== 'PATCH') {
                throw new TryItBuildError(`${field.name} is required.`);
            }
            continue;
        }
        attributes[field.name] = coerceFieldValue(field, raw);
    }

    if (action.method.toUpperCase() === 'PATCH' && Object.keys(attributes).length === 0) {
        throw new TryItBuildError('Send at least one attribute.');
    }

    if (!jsonApi) return attributes;

    const type = resourceNameFromPath(action.path);
    if (!type) throw new TryItBuildError('Could not determine the resource type.');

    const data: Record<string, unknown> = { type, attributes };
    if (pathParameterNames(action.path).includes('id')) {
        data.id = pathParams.id?.trim();
    }
    return { data };
}

function previewRequest(
    method: string,
    path: string,
    query: Record<string, string>,
    headers: Record<string, string>,
    body: unknown,
    action: DocsAction,
): string {
    const lines = [`${method} ${path}`];
    for (const [key, value] of Object.entries(query)) {
        lines.push(`${key} = ${value}`);
    }
    if (headers.Authorization) {
        lines.push('Authorization: Bearer {token}');
    }
    if (headers['Content-Type']) {
        lines.push(`Content-Type: ${headers['Content-Type']}`);
    }
    if (body && typeof body === 'object') {
        flattenPreview(body as Record<string, unknown>, '', lines);
    }
    if (lines.length === 1 && action.id === 'list') {
        lines.push('No filters');
    }
    return lines.join('\n');
}

function flattenPreview(value: Record<string, unknown>, prefix: string, lines: string[]): void {
    for (const [key, entry] of Object.entries(value)) {
        const path = prefix ? `${prefix}.${key}` : key;
        if (entry && typeof entry === 'object' && !Array.isArray(entry)) {
            flattenPreview(entry as Record<string, unknown>, path, lines);
        } else {
            lines.push(`${path} = ${typeof entry === 'string' ? entry : JSON.stringify(entry)}`);
        }
    }
}

export async function sendTryItRequest(built: BuiltTryItRequest): Promise<{
    status: number;
    body: string | null;
}> {
    const response = await fetch(built.url, {
        method: built.method,
        headers: built.headers,
        body: built.body === null ? undefined : JSON.stringify(built.body),
    });

    if (response.status === 204) {
        return { status: 204, body: null };
    }

    const text = await response.text();
    if (text.trim() === '') {
        return { status: response.status, body: null };
    }

    try {
        return { status: response.status, body: JSON.stringify(JSON.parse(text) as unknown, null, 2) };
    } catch {
        return { status: response.status, body: text };
    }
}

export function originFromWindow(): string {
    if (typeof window === 'undefined') return '';
    return window.location.origin;
}
