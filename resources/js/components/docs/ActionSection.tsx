import { useEffect, useState } from 'react';
import { Link } from '@inertiajs/react';

import { InlineCode } from './InlineCode';
import { MethodLabel } from './MethodLabel';
import { RequestBlock, ResponseBlock } from './CodeBlock';
import { RequestAttributesTable, ReturnsTable } from './FieldList';
import type { DocsAction, DocsParameter } from './types';

function isFilter(name: string): boolean {
    return (
        name !== '_limit' &&
        name !== '_offset' &&
        name !== '_sort' &&
        name !== 'fields' &&
        name !== 'reveal' &&
        name !== 'reveal_sensitive' &&
        name !== 'X-Reveal-Secrets'
    );
}

function pathParameters(path: string): DocsParameter[] {
    const matches = [...path.matchAll(/\{([^}]+)\}/g)];
    return matches.map((match) => {
        const name = match[1] ?? '';
        return {
            name,
            schema: name === 'id' ? 'uuid · path · required' : 'string · path · required',
            description:
                name === 'id'
                    ? 'Canonical UUID of the target record.'
                    : `Path parameter \`${name}\` interpolated into the request URL.`,
        };
    });
}

export function ActionSection({
    action,
    heading = 'h1',
    objectHref,
}: {
    action: DocsAction;
    heading?: 'h1' | 'h2';
    /** Resource object page — enables deep links from request/returns tables. */
    objectHref?: string;
}) {
    const pathParams = pathParameters(action.path);
    const visible = action.parameters.filter((parameter) => !isFilter(parameter.name));
    const filters = action.parameters.filter((parameter) => isFilter(parameter.name));
    const hasParameters = pathParams.length > 0 || visible.length > 0 || filters.length > 0;
    const Heading = heading;

    return (
        <article>
            <div className="grid items-start gap-7 lg:grid-cols-[minmax(0,1fr)_minmax(21rem,24.75rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,25.5rem)] lg:gap-9">
                <div className="min-w-0 lg:col-start-1">
                    <Heading className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">
                        {action.summary}
                    </Heading>
                    <EndpointBar method={action.method} path={action.path} />
                    {action.description.trim() !== '' && (
                        <p className="mt-4 max-w-[65ch] text-[15px] leading-6 break-words whitespace-pre-line text-soft">
                            <InlineCode text={action.description} />
                        </p>
                    )}
                </div>

                <div className="flex min-w-0 flex-col gap-4 overscroll-contain max-lg:max-h-80 max-lg:overflow-y-auto lg:sticky lg:top-[84px] lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6.5rem)] lg:self-start lg:overflow-y-auto">
                    {action.request && <RequestBlock curl={action.request.curl} body={action.request.body} />}
                    <ResponseBlock status={action.response.status} body={action.response.body} />
                </div>

                <div className="min-w-0 lg:col-start-1">
                    {hasParameters && (
                        <section id="parameters" className="scroll-mt-20">
                            <h2 className="group/heading flex items-center gap-2 text-[17px] font-semibold tracking-[-0.015em] text-foreground">
                                <span>Parameters</span>
                                <a
                                    href="#parameters"
                                    aria-label="Link to Parameters"
                                    className="focus-ring rounded-sm font-mono text-[13px] font-normal text-faint opacity-0 transition-opacity group-hover/heading:opacity-100 hover:text-accent-text focus:opacity-100"
                                >
                                    #
                                </a>
                            </h2>
                            {(pathParams.length > 0 || visible.length > 0) && (
                                <div className="mt-3">
                                    <ParameterList parameters={[...pathParams, ...visible]} />
                                </div>
                            )}
                            <FilterDisclosure actionId={action.id} filters={filters} />
                        </section>
                    )}
                    <RequestAttributesTable fields={action.requestAttributes} objectHref={objectHref} />
                    <ReturnsTable rows={action.returns.rows} summary={action.returns.summary} objectHref={objectHref} />
                    {action.errors.length > 0 && (
                        <div className="mt-6 flex flex-wrap items-center gap-2 text-[13px] text-muted">
                            <span>Possible errors:</span>
                            {action.errors.map((code) => (
                                <Link
                                    key={code}
                                    href={`/docs/errors#${code}`}
                                    className="focus-ring inline-flex items-center rounded-[6px] border border-line bg-surface px-2 py-0.5 font-mono text-[12px] font-medium text-foreground transition-colors hover:border-line-strong hover:text-accent-text"
                                >
                                    {code}
                                </Link>
                            ))}
                        </div>
                    )}
                </div>
            </div>
        </article>
    );
}

function EndpointBar({ method, path }: { method: string; path: string }) {
    const [status, setStatus] = useState<'idle' | 'copied' | 'failed'>('idle');
    const copyText = `${method.toUpperCase()} ${path}`;

    useEffect(() => {
        if (status === 'idle') return;
        const timeout = window.setTimeout(() => setStatus('idle'), 1800);
        return () => window.clearTimeout(timeout);
    }, [status]);

    const display = status === 'copied' ? 'Copied' : status === 'failed' ? 'Failed' : 'Copy';

    return (
        <div className="mt-3.5 flex items-center gap-2.5 rounded-[10px] border border-line bg-surface px-3 py-1.5 sm:py-2">
            <MethodLabel method={method} />
            <code className="min-w-0 flex-1 font-mono text-[13px] font-medium break-all text-foreground">{path}</code>
            <button
                type="button"
                aria-label={
                    status === 'copied' ? 'Copied endpoint' : status === 'failed' ? 'Copy failed' : `Copy ${copyText}`
                }
                onClick={() => {
                    if (!navigator.clipboard) {
                        setStatus('failed');
                        return;
                    }
                    void navigator.clipboard.writeText(copyText).then(
                        () => setStatus('copied'),
                        () => setStatus('failed'),
                    );
                }}
                className="focus-ring inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded px-2 text-[12px] font-medium text-muted transition-colors hover:text-foreground sm:min-h-7 sm:min-w-0"
            >
                <span aria-live="polite">{display}</span>
            </button>
        </div>
    );
}

function ParameterList({ parameters }: { parameters: DocsParameter[] }) {
    return (
        <dl className="border-t border-line">
            {parameters.map((parameter) => (
                <div
                    key={parameter.name}
                    id={`param-${parameter.name}`}
                    className="min-w-0 scroll-mt-20 border-b border-line py-3 transition-colors target:bg-accent/10"
                >
                    <dt className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
                        <code className="font-mono text-[13px] font-medium break-all text-foreground">
                            {parameter.name}
                        </code>
                        {parameter.schema && (
                            <span className="font-mono text-[11px] text-muted">{parameter.schema}</span>
                        )}
                        {parameter.in && parameter.in !== 'query' && (
                            <span className="font-mono text-[11px] text-muted">{parameter.in}</span>
                        )}
                    </dt>
                    {parameter.description !== '' && (
                        <dd className="mt-1 max-w-[65ch] text-[13px] leading-5 break-words text-muted">
                            <InlineCode text={parameter.description} />
                        </dd>
                    )}
                </div>
            ))}
        </dl>
    );
}

function groupFilters(filters: DocsParameter[]) {
    const order: string[] = [];
    const groups = new Map<string, { operators: { name: string; description: string }[] }>();

    for (const filter of filters) {
        const split = filter.name.split('__');
        const field = split[0] ?? filter.name;
        const operator = split.length > 1 ? split.slice(1).join('__') : 'eq';
        const group = groups.get(field);

        if (group) {
            group.operators.push({ name: operator, description: filter.description });
        } else {
            groups.set(field, {
                operators: [{ name: operator, description: filter.description }],
            });
            order.push(field);
        }
    }

    return order.map((field) => ({
        field,
        operators: groups.get(field)?.operators ?? [],
    }));
}

function FilterDisclosure({ actionId, filters }: { actionId: string; filters: DocsParameter[] }) {
    const grouped = groupFilters(filters);
    const [open, setOpen] = useState(() => grouped.length <= 8);

    if (grouped.length === 0) return null;

    const panelId = `${actionId}-filters`;

    return (
        <div className="mt-5 min-w-0 overflow-hidden rounded-[12px] border border-line bg-surface">
            <button
                type="button"
                className="focus-ring flex min-h-11 w-full flex-wrap items-center justify-between gap-x-3 gap-y-1 px-4 py-2.5 text-left transition-colors hover:bg-surface-subtle"
                aria-expanded={open}
                aria-controls={panelId}
                aria-label={`Filters, ${grouped.length} ${grouped.length === 1 ? 'field' : 'fields'}`}
                onClick={() => setOpen((value) => !value)}
            >
                <span className="flex items-center gap-2">
                    <Chevron open={open} />
                    <span className="text-[13px] font-semibold text-foreground">Filters</span>
                    <span
                        aria-hidden="true"
                        className="rounded-full bg-bg px-2 py-0.5 font-mono text-[11px] font-medium tabular-nums text-muted"
                    >
                        {grouped.length} {grouped.length === 1 ? 'field' : 'fields'}
                    </span>
                </span>
                <span className="font-mono text-[11px] text-faint">field__operator=value</span>
            </button>
            <div id={panelId} hidden={!open} className="border-t border-line px-4 py-3">
                <dl className="divide-y divide-line">
                    {grouped.map((filter) => (
                        <div
                            key={filter.field}
                            id={`filter-${filter.field}`}
                            className="flex min-w-0 scroll-mt-20 flex-wrap items-center justify-between gap-2 py-2.5 first:pt-0 last:pb-0 target:bg-accent/10"
                        >
                            <dt className="font-mono text-[13px] font-medium break-all text-foreground">
                                {filter.field}
                            </dt>
                            <dd className="flex flex-wrap items-center gap-1.5">
                                {filter.operators.map((operator) => (
                                    <span
                                        key={operator.name}
                                        title={operator.description || undefined}
                                        className="rounded border border-line bg-bg px-1.5 py-0.5 font-mono text-[11px] text-muted"
                                    >
                                        {operator.name}
                                    </span>
                                ))}
                            </dd>
                        </div>
                    ))}
                </dl>
            </div>
        </div>
    );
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
