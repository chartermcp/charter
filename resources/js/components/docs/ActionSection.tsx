import { useState } from 'react';
import { Link } from '@inertiajs/react';

import { InlineCode } from './InlineCode';
import { MethodLabel } from './MethodLabel';
import { RequestBlock, ResponseBlock } from './CodeBlock';
import { RequestAttributesTable, ReturnsTable } from './FieldList';
import type { DocsAction, DocsParameter } from './types';

function isFilter(name: string): boolean {
    return name !== '_limit' && name !== '_offset' && name !== '_sort' && name !== 'fields';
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
    const visible = action.parameters.filter((parameter) => !isFilter(parameter.name));
    const filters = action.parameters.filter((parameter) => isFilter(parameter.name));
    const hasParameters = visible.length > 0 || filters.length > 0;
    const Heading = heading;

    return (
        <article>
            <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(20rem,24rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,26rem)] lg:gap-8">
                <div className="min-w-0 lg:col-start-1">
                    <Heading className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">
                        {action.summary}
                    </Heading>
                    <div className="mt-3 flex flex-wrap items-center gap-x-2.5 gap-y-1">
                        <MethodLabel method={action.method} />
                        <code className="min-w-0 font-mono text-[13px] break-all text-soft">{action.path}</code>
                    </div>
                    {action.description.trim() !== '' && (
                        <p className="mt-4 max-w-[48rem] text-[15px] leading-7 break-words whitespace-pre-line text-soft">
                            <InlineCode text={action.description} />
                        </p>
                    )}
                </div>
                <div className="flex min-w-0 flex-col gap-4 lg:sticky lg:top-20 lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6rem)] lg:self-start lg:overflow-y-auto">
                    {action.request && <RequestBlock curl={action.request.curl} body={action.request.body} />}
                    <ResponseBlock status={action.response.status} body={action.response.body} />
                </div>
                <div className="min-w-0 lg:col-start-1">
                    {hasParameters && (
                        <h2 className="text-[11px] font-medium tracking-[0.14em] text-faint uppercase">
                            Parameters
                        </h2>
                    )}
                    {visible.length > 0 && (
                        <div className="mt-4">
                            <ParameterList parameters={visible} />
                        </div>
                    )}
                    <FilterDisclosure actionId={action.id} filters={filters} />
                    <RequestAttributesTable fields={action.requestAttributes} objectHref={objectHref} />
                    <ReturnsTable
                        rows={action.returns.rows}
                        summary={action.returns.summary}
                        objectHref={objectHref}
                    />
                    {action.errors.length > 0 && (
                        <p className="mt-6 text-sm leading-6 text-muted">
                            Errors:{' '}
                            {action.errors.map((code, index) => (
                                <span key={code}>
                                    {index > 0 && ', '}
                                    <Link
                                        href={`/docs/errors#${code}`}
                                        className={`focus-ring rounded-sm font-mono text-[13px] text-foreground underline decoration-line-strong underline-offset-2 hover:text-accent-text hover:decoration-accent`}
                                    >
                                        {code}
                                    </Link>
                                </span>
                            ))}
                        </p>
                    )}
                </div>
            </div>
        </article>
    );
}

function ParameterList({ parameters }: { parameters: DocsParameter[] }) {
    return (
        <dl className="space-y-4">
            {parameters.map((parameter) => (
                <div key={parameter.name} className="min-w-0">
                    <dt className="font-mono text-[13px] break-all text-foreground">{parameter.name}</dt>
                    {parameter.description !== '' && (
                        <dd className="mt-1 text-sm leading-6 break-words text-muted">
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
    const groups = new Map<string, { operators: string[]; description: string }>();

    for (const filter of filters) {
        const split = filter.name.split('__');
        const field = split[0] ?? filter.name;
        const operator = split.length > 1 ? split.slice(1).join('__') : 'eq';
        const group = groups.get(field);

        if (group) {
            group.operators.push(operator);
            if (group.description === '' && filter.description !== '') group.description = filter.description;
        } else {
            groups.set(field, {
                operators: [operator],
                description: filter.description,
            });
            order.push(field);
        }
    }

    return order.map((field) => {
        const group = groups.get(field);
        return { field, operators: group?.operators ?? [], description: group?.description ?? '' };
    });
}

function FilterDisclosure({ actionId, filters }: { actionId: string; filters: DocsParameter[] }) {
    const [open, setOpen] = useState(false);
    const grouped = groupFilters(filters);

    if (grouped.length === 0) return null;

    const panelId = `${actionId}-filters`;

    return (
        <div className="mt-4 min-w-0">
            <button
                type="button"
                className={`focus-ring flex min-h-11 w-full items-center gap-2 rounded-[10px] bg-surface px-3 text-left text-sm font-medium text-soft hover:text-foreground sm:w-fit`}
                aria-expanded={open}
                aria-controls={panelId}
                aria-label={`Filters, ${grouped.length} fields`}
                onClick={() => setOpen((value) => !value)}
            >
                <Chevron open={open} />
                <span>Filters</span>
                <span aria-hidden="true" className="shrink-0 tabular-nums text-faint">
                    {grouped.length}
                </span>
            </button>
            <div id={panelId} hidden={!open} className="mt-4">
                <dl className="space-y-4">
                    {grouped.map((filter) => (
                        <div key={filter.field} className="min-w-0">
                            <dt className="font-mono text-[13px] break-all text-foreground">
                                {filter.field}
                                <span className="ml-2 font-sans text-[12px] text-faint">{filter.operators.join(', ')}</span>
                            </dt>
                            {filter.description !== '' && (
                                <dd className="mt-1 text-sm leading-6 break-words text-muted">
                                    <InlineCode text={filter.description} />
                                </dd>
                            )}
                        </div>
                    ))}
                </dl>
            </div>
        </div>
    );
}

function Chevron({ open }: { open: boolean }) {
    return (
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true" className="shrink-0">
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
