import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { Link } from '@inertiajs/react';

import { CopyButton, highlightJson } from './CodeBlock';
import {
    actionNeedsAuth,
    createActionFor,
    DEFAULT_LIST_LIMIT,
    fieldsFromRequestBody,
    listFiltersFor,
    loadDocsResourceFields,
    loginHref,
    normalizeFields,
    pathParameterNames,
    resourceNameFromPath,
    sortableFields,
    tryItExpandedHelper,
    tryItHelper,
} from './docsMeta';
import { TryItFields } from './TryItFields';
import { TryItFilters } from './TryItFilters';
import {
    buildTryItRequest,
    originFromWindow,
    sendTryItRequest,
    TryItBuildError,
    type TryItListState,
} from './tryItRequest';
import type { DocsAction, DocsField, DocsNav } from './types';
import { useDocsToken } from './useDocsToken';

export function TryIt({
    action,
    nav,
    resourceLabel,
    resourceHref,
    anonymous = false,
    picker,
}: {
    action: DocsAction;
    nav: DocsNav;
    resourceLabel?: string;
    resourceHref?: string;
    anonymous?: boolean;
    picker?: ReactNode;
}) {
    const stored = useDocsToken();
    const [open, setOpen] = useState(false);
    const panelId = `try-it-${action.id}`;

    return (
        <section className="mt-10 overflow-hidden rounded-[12px] border border-line bg-surface">
            <div className="flex flex-wrap items-center gap-3 px-4 py-3">
                <button
                    type="button"
                    className="focus-ring flex min-h-11 min-w-0 flex-1 items-center gap-2 text-left"
                    aria-expanded={open}
                    aria-controls={panelId}
                    onClick={() => setOpen((value) => !value)}
                >
                    <Chevron open={open} />
                    <span className="min-w-0">
                        <span className="block text-[15px] font-semibold text-foreground">Try it</span>
                        <span className="block text-[13px] text-muted">{tryItHelper(action, resourceLabel)}</span>
                    </span>
                </button>
                {picker}
            </div>
            <div id={panelId} hidden={!open} className="border-t border-line px-4 py-4">
                {open && (
                    <TryItPanel
                        action={action}
                        nav={nav}
                        resourceHref={resourceHref}
                        anonymous={anonymous}
                        token={stored?.token ?? null}
                    />
                )}
            </div>
        </section>
    );
}

function TryItPanel({
    action,
    nav,
    resourceHref,
    anonymous,
    token,
}: {
    action: DocsAction;
    nav: DocsNav;
    resourceHref?: string;
    anonymous: boolean;
    token: string | null;
}) {
    const needsAuth = actionNeedsAuth(action) && !anonymous;
    const [fields, setFields] = useState<DocsField[]>(() => fieldsFromRequestBody(action));
    const [resourceFields, setResourceFields] = useState<DocsField[]>(() => normalizeFields(action.requestAttributes));
    const [values, setValues] = useState<Record<string, string>>({});
    const pathNames = pathParameterNames(action.path);
    const [pathParams, setPathParams] = useState<Record<string, string>>({});
    const [list, setList] = useState<TryItListState>({
        limit: String(DEFAULT_LIST_LIMIT),
        offset: '0',
        sort: '',
        filters: [],
    });
    const [sending, setSending] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [preview, setPreview] = useState<string | null>(null);
    const [live, setLive] = useState<{ status: number; body: string | null } | null>(null);

    useEffect(() => {
        setFields(fieldsFromRequestBody(action));
        setValues({});
        setPathParams({});
        setList({ limit: String(DEFAULT_LIST_LIMIT), offset: '0', sort: '', filters: [] });
        setPreview(null);
        setLive(null);
        setError(null);
    }, [action]);

    useEffect(() => {
        if (!resourceHref || action.id !== 'list') return;
        let cancelled = false;
        void loadDocsResourceFields(resourceHref).then((loaded) => {
            if (!cancelled) setResourceFields(loaded);
        });
        return () => {
            cancelled = true;
        };
    }, [action.id, resourceHref]);

    const filters = useMemo(() => listFiltersFor(action, resourceFields), [action, resourceFields]);
    const sortable = useMemo(() => sortableFields(action, resourceFields), [action, resourceFields]);
    const resourceName = resourceNameFromPath(action.path);
    const create = resourceName ? createActionFor(nav, resourceName) : null;

    if (needsAuth && !token) {
        return (
            <div className="space-y-3">
                <p className="text-[14px] text-soft">Log in to try this request.</p>
                <Link
                    href={loginHref(nav)}
                    className="focus-ring inline-flex h-10 items-center rounded-[9px] bg-foreground px-4 text-[13px] font-medium text-ink"
                >
                    Log in
                </Link>
            </div>
        );
    }

    const send = async () => {
        setSending(true);
        setError(null);
        try {
            const built = buildTryItRequest({
                action,
                fields,
                values,
                pathParams,
                list: action.id === 'list' ? list : null,
                token,
                origin: originFromWindow(),
            });
            setPreview(built.preview);
            const result = await sendTryItRequest(built);
            setLive(result);
        } catch (caught) {
            setLive(null);
            setError(caught instanceof TryItBuildError ? caught.message : 'The request could not be sent.');
        } finally {
            setSending(false);
        }
    };

    return (
        <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(18rem,24rem)]">
            <div className="min-w-0 space-y-4">
                <p className="text-[13px] text-muted">{tryItExpandedHelper(action)}</p>
                {action.id === 'list' ? (
                    <TryItFilters filters={filters} sortable={sortable} state={list} onChange={setList} />
                ) : (
                    <TryItFields
                        fields={fields}
                        values={values}
                        onChange={(name, value) => setValues((current) => ({ ...current, [name]: value }))}
                        token={token}
                        pathParams={pathParams}
                        pathNames={pathNames}
                        onPathChange={(name, value) => setPathParams((current) => ({ ...current, [name]: value }))}
                    />
                )}
                {error && (
                    <p role="alert" className="text-[13px] text-danger">
                        {error}
                    </p>
                )}
                <div className="flex flex-wrap items-center gap-3">
                    <button
                        type="button"
                        onClick={() => void send()}
                        disabled={sending}
                        className="focus-ring inline-flex h-10 items-center rounded-[9px] bg-foreground px-4 text-[13px] font-medium text-ink disabled:opacity-50"
                    >
                        {sending ? 'Sending…' : 'Send request'}
                    </button>
                    {!token && (
                        <span className="text-[12px] text-muted">Uses the stored token when you are logged in.</span>
                    )}
                </div>
                {live && action.id === 'list' && live.status >= 200 && live.status < 300 && create && (
                    <Link
                        href={create.href}
                        className="focus-ring inline-flex text-[13px] font-medium text-accent-text"
                    >
                        {create.summary} →
                    </Link>
                )}
            </div>
            <div className="min-w-0 space-y-3">
                {preview && (
                    <ResultWell title="Generated request" copy={preview}>
                        <pre className="overflow-x-auto px-4 py-3 font-mono text-[12px] leading-5 whitespace-pre-wrap text-[#E4E4E7]">
                            {preview}
                        </pre>
                    </ResultWell>
                )}
                {live && (
                    <ResultWell title="Live response" status={live.status} copy={live.body ?? ''}>
                        {live.body === null ? (
                            <p className="px-4 py-3 text-[13px] text-[#A1A1AA]">Empty body</p>
                        ) : (
                            <pre className="overflow-x-auto px-4 py-3 font-mono text-[12px] leading-5 whitespace-pre-wrap text-[#E4E4E7]">
                                {looksLikeJson(live.body) ? highlightJson(live.body) : live.body}
                            </pre>
                        )}
                    </ResultWell>
                )}
            </div>
        </div>
    );
}

function ResultWell({
    title,
    status,
    copy,
    children,
}: {
    title: string;
    status?: number;
    copy: string;
    children: ReactNode;
}) {
    return (
        <div className="overflow-hidden rounded-[12px] border border-[#3B3B48] bg-[#16161B] text-[#E4E4E7]">
            <div className="flex items-center gap-2 border-b border-[#2A2A35] bg-[#1C1C24] px-3.5 py-2.5">
                {status !== undefined && (
                    <span className="rounded-[5px] bg-white/[0.08] px-1.5 py-px font-mono text-[11px] font-semibold">
                        {status}
                    </span>
                )}
                <p className="text-xs font-medium">{title}</p>
                {copy !== '' && (
                    <div className="ml-auto">
                        <CopyButton text={copy} label={`Copy ${title.toLowerCase()}`} />
                    </div>
                )}
            </div>
            {children}
        </div>
    );
}

function looksLikeJson(value: string): boolean {
    const trimmed = value.trim();
    return trimmed.startsWith('{') || trimmed.startsWith('[');
}

function Chevron({ open }: { open: boolean }) {
    return (
        <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" className="shrink-0 text-muted">
            <path
                d={open ? 'M4 6l4 4 4-4' : 'M6 4l4 4-4 4'}
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
                strokeLinejoin="round"
            />
        </svg>
    );
}

export function TryItActionPicker({
    actions,
    value,
    onChange,
}: {
    actions: { id: string; label: string }[];
    value: string;
    onChange: (id: string) => void;
}) {
    return (
        <select
            aria-label="Try it action"
            value={value}
            onChange={(event) => onChange(event.target.value)}
            onClick={(event) => event.stopPropagation()}
            className="focus-ring h-9 rounded-[8px] border border-line bg-bg px-2 text-[13px] text-foreground"
        >
            {actions.map((action) => (
                <option key={action.id} value={action.id}>
                    {action.label}
                </option>
            ))}
        </select>
    );
}
