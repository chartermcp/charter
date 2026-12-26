import type { DocsAction, DocsField, DocsListFilter, DocsNav, DocsParameter } from './types';

const RESERVED_QUERY = new Set([
    '_limit',
    '_offset',
    '_sort',
    'fields',
    'reveal',
    'reveal_sensitive',
    'X-Reveal-Secrets',
]);

const PUBLIC_ACTION_IDS = new Set(['issue-token', 'issue-token-from-session', 'sign-up']);

export const SENSITIVE_MASK = '••••••••';
export const MAX_LIST_FILTERS = 20;
export const DEFAULT_LIST_LIMIT = 100;

type LooseField = Partial<DocsField> & Pick<DocsField, 'name' | 'type' | 'required'>;

export function normalizeField(field: LooseField): DocsField {
    const description = field.description ?? null;
    return {
        name: field.name,
        type: field.type,
        required: field.required,
        sensitive: field.sensitive,
        description,
        enumValues: field.enumValues?.length ? field.enumValues : parseEnumValues(description),
        relationResource: field.relationResource ?? parseRelationResource(description),
        searchable: field.searchable ?? false,
        writable: field.writable ?? true,
    };
}

export function normalizeFields(fields: LooseField[] | undefined): DocsField[] {
    return (fields ?? []).map(normalizeField);
}

export function parseEnumValues(description: string | null): string[] {
    if (!description) return [];
    const match = description.match(/One of ([^.]+)\./i);
    if (!match?.[1]) return [];
    return match[1]
        .split(',')
        .map((value) => value.trim())
        .filter(Boolean);
}

export function parseRelationResource(description: string | null): string | null {
    if (!description) return null;
    const match = description.match(/Relates to ([a-z0-9_]+)/i);
    return match?.[1] ?? null;
}

export function isFilterParameter(name: string): boolean {
    return !RESERVED_QUERY.has(name);
}

export function listFiltersFor(action: DocsAction, fields: DocsField[] = []): DocsListFilter[] {
    if (action.filters && action.filters.length > 0) {
        return action.filters.map((filter) => ({
            field: filter.field,
            type: filter.type,
            operators: filter.operators,
            sensitive: filter.sensitive,
            enumValues: filter.enumValues ?? [],
            relationResource: filter.relationResource ?? null,
        }));
    }

    return deriveFilters(action.parameters, fields);
}

function deriveFilters(parameters: DocsParameter[], fields: DocsField[]): DocsListFilter[] {
    const byName = new Map(fields.map((field) => [field.name, field]));
    const order: string[] = [];
    const groups = new Map<string, string[]>();

    for (const parameter of parameters) {
        if (!isFilterParameter(parameter.name)) continue;
        const split = parameter.name.split('__');
        const field = split[0] ?? parameter.name;
        const operator = split.length > 1 ? split.slice(1).join('__') : 'eq';
        const operators = groups.get(field);
        if (operators) {
            operators.push(operator);
        } else {
            groups.set(field, [operator]);
            order.push(field);
        }
    }

    return order.map((field) => {
        const meta = byName.get(field);
        const operators = groups.get(field) ?? [];
        const sensitive =
            meta?.sensitive === true ||
            (operators.length > 0 &&
                operators.every((operator) => operator === 'is_null' || operator === 'is_not_null'));
        return {
            field,
            type: meta?.type ?? (field === 'id' ? 'uuid' : field.endsWith('_at') ? 'datetime' : 'string'),
            operators: sensitive
                ? operators.filter((operator) => operator === 'is_null' || operator === 'is_not_null')
                : operators,
            sensitive,
            enumValues: meta?.enumValues ?? [],
            relationResource: meta?.relationResource ?? null,
        };
    });
}

export function sortableFields(action: DocsAction, fields: DocsField[] = []): string[] {
    const names = new Set<string>(['id', 'created_at', 'updated_at']);
    for (const field of fields) {
        if (!field.sensitive) names.add(field.name);
    }
    for (const filter of listFiltersFor(action, fields)) {
        if (!filter.sensitive) names.add(filter.field);
    }
    const ordered = ['id', 'created_at', 'updated_at', ...fields.map((field) => field.name)];
    const extras = [...names].filter((name) => !ordered.includes(name)).sort();
    return [...ordered.filter((name) => names.has(name)), ...extras];
}

export function actionNeedsAuth(action: DocsAction): boolean {
    if (PUBLIC_ACTION_IDS.has(action.id)) return false;
    const curl = action.request?.curl ?? '';
    if (curl.includes('Authorization: Bearer')) return true;
    if (curl !== '' && !curl.includes('Authorization: Bearer')) return false;
    if (action.path.startsWith('/api/')) return action.errors.includes('401');
    return action.errors.includes('401');
}

export function loginHref(nav: DocsNav): string {
    const issue =
        nav.authentication.actions.find((action) => action.id === 'issue-token') ??
        nav.authentication.actions.find((action) => action.id === 'issue-token-from-session');
    return issue?.href ?? '/docs/authentication';
}

export function firstListableResource(nav: DocsNav) {
    const customers = nav.resources.find(
        (resource) => resource.name === 'customers' && resource.actions.some((action) => action.id === 'list'),
    );
    if (customers) return customers;
    return nav.resources.find((resource) => resource.actions.some((action) => action.id === 'list')) ?? null;
}

export function createActionFor(nav: DocsNav, resourceName: string) {
    const resource = nav.resources.find((item) => item.name === resourceName);
    return resource?.actions.find((action) => action.id === 'create') ?? null;
}

export function resourceNameFromPath(path: string): string | null {
    const match = path.match(/^\/v1\/([^/{]+)/);
    return match?.[1] ?? null;
}

export function pathParameterNames(path: string): string[] {
    return [...path.matchAll(/\{([^}]+)\}/g)].map((match) => match[1] ?? '').filter(Boolean);
}

export function fieldsFromRequestBody(action: DocsAction): DocsField[] {
    if (action.requestAttributes.length > 0) {
        return normalizeFields(action.requestAttributes).filter((field) => field.writable);
    }

    const body = action.request?.body;
    if (!body) return [];

    try {
        const parsed = JSON.parse(body) as Record<string, unknown>;
        const attributes =
            parsed.data && typeof parsed.data === 'object' && parsed.data !== null && 'attributes' in parsed.data
                ? ((parsed.data as { attributes?: Record<string, unknown> }).attributes ?? {})
                : parsed;
        return Object.keys(attributes).map((name) =>
            normalizeField({
                name,
                type: inferType(name, attributes[name]),
                required: action.method !== 'PATCH',
                description: null,
                writable: true,
            }),
        );
    } catch {
        return [];
    }
}

function inferType(name: string, value: unknown): string {
    if (typeof value === 'boolean') return 'boolean';
    if (typeof value === 'number') return 'number';
    if (name.includes('password')) return 'password';
    if (name === 'email' || name.endsWith('_email')) return 'email';
    if (typeof value === 'object' && value !== null) return 'json';
    return 'string';
}

export function tryItHelper(action: DocsAction, resourceLabel?: string): string {
    const noun = resourceLabel ?? 'this request';
    switch (action.id) {
        case 'list':
            return `Expand the form to list ${noun}.`;
        case 'create':
            return `Expand the form to create ${singularNoun(noun)}.`;
        case 'get':
            return `Expand the form to get ${singularNoun(noun)}.`;
        case 'update':
            return `Expand the form to update ${singularNoun(noun)}.`;
        case 'replace':
            return `Expand the form to replace ${singularNoun(noun)}.`;
        case 'delete':
            return `Expand the form to delete ${singularNoun(noun)}.`;
        default:
            return `Expand the form to try ${action.summary.toLowerCase()}.`;
    }
}

export function tryItExpandedHelper(action: DocsAction): string {
    if (action.id === 'list') return 'List with no filters, or add a filter. Charter sends the query.';
    if (action.path.startsWith('/v1/') && ['POST', 'PUT', 'PATCH'].includes(action.method.toUpperCase())) {
        return 'Fill the fields. Charter builds the JSON:API body.';
    }
    return 'Fill the fields. Charter sends the request.';
}

function singularNoun(label: string): string {
    if (label.endsWith('s') && !label.endsWith('ss')) return label.slice(0, -1);
    return label;
}

export function inertiaVersion(): string {
    if (typeof document === 'undefined') return '';
    const script = document.querySelector<HTMLScriptElement>('script[data-page="app"][type="application/json"]');
    if (!script?.textContent) return '';
    try {
        const page = JSON.parse(script.textContent) as { version?: string };
        return page.version ?? '';
    } catch {
        return '';
    }
}

export async function loadDocsAction(href: string): Promise<DocsAction> {
    const response = await fetch(href, {
        headers: {
            Accept: 'text/html, application/xhtml+xml',
            'X-Inertia': 'true',
            'X-Requested-With': 'XMLHttpRequest',
            'X-Inertia-Version': inertiaVersion(),
        },
    });
    if (!response.ok) {
        throw new Error(`Could not load ${href}`);
    }
    const page = (await response.json()) as { props?: { action?: DocsAction } };
    if (!page.props?.action) {
        throw new Error(`No action payload for ${href}`);
    }
    return page.props.action;
}

export async function loadDocsResourceFields(href: string): Promise<DocsField[]> {
    const response = await fetch(href, {
        headers: {
            Accept: 'text/html, application/xhtml+xml',
            'X-Inertia': 'true',
            'X-Requested-With': 'XMLHttpRequest',
            'X-Inertia-Version': inertiaVersion(),
        },
    });
    if (!response.ok) return [];
    const page = (await response.json()) as { props?: { resource?: { fields?: LooseField[] } } };
    return normalizeFields(page.props?.resource?.fields);
}
