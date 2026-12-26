import { useEffect, useState } from 'react';
import { Link } from '@inertiajs/react';

import { ActionList } from '../../components/docs/ActionList';
import { RequestBlock } from '../../components/docs/CodeBlock';
import { firstListableResource, loginHref } from '../../components/docs/docsMeta';
import { InlineCode } from '../../components/docs/InlineCode';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { ReadOnlyBadge } from '../../components/docs/ReadOnlyBadge';
import type { DocsIndexProps } from '../../components/docs/types';
import { useDocsToken } from '../../components/docs/useDocsToken';

const focusRing = 'focus-ring';

export default function Index({ nav, baseUrl, description, sections, spec }: DocsIndexProps) {
    const stored = useDocsToken();
    const listable = firstListableResource(nav);
    const listAction = listable?.actions.find((action) => action.id === 'list');
    const createAction = listable?.actions.find((action) => action.id === 'create');
    const listCurl = listAction
        ? `curl -X GET ${baseUrl}${listAction.path} \\\n  -H "Authorization: Bearer {token}"`
        : null;
    const resourceMeta = new Map(
        nav.resources.map((item) => [
            item.name,
            {
                path: item.actions.find((action) => action.id === 'list')?.path ?? item.actions[0]?.path,
                count: item.actions.length,
            },
        ]),
    );

    return (
        <DocsLayout title="Overview" nav={nav} active={{ group: 'overview' }}>
            <header className="max-w-[51.25rem]">
                <h1 className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">
                    Make the first call
                </h1>
                <div className="mt-3.5 max-w-[65ch] space-y-3.5">
                    {paragraphs(description).map((paragraph, index) => (
                        <p
                            key={`${index}:${paragraph.slice(0, 24)}`}
                            className="text-[15px] leading-[25px] break-words whitespace-pre-line text-soft"
                        >
                            <InlineCode text={paragraph} />
                        </p>
                    ))}
                </div>
                <div className="mt-4 flex flex-wrap items-center gap-x-5 gap-y-2.5">
                    <CopyableBaseChip value={baseUrl} />
                    <div className="flex items-center gap-2">
                        <span className="text-[11px] font-semibold tracking-[0.08em] text-muted uppercase">Media</span>
                        <code className="rounded-[6px] border border-line bg-surface px-2 py-0.5 font-mono text-[12px] text-foreground">
                            application/vnd.api+json
                        </code>
                    </div>
                </div>
            </header>

            <section className="mt-10 grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_minmax(18rem,24rem)]">
                <div className="max-w-[36rem]">
                    <p className="text-[15px] leading-6 text-soft">
                        This server returns JSON:API records under <code className="font-mono text-[13px]">/v1</code>.
                        Log in, list {listable ? listable.label.toLowerCase() : 'a resource'} with Try it, then create a
                        record.
                    </p>
                    <ol className="mt-6 space-y-5">
                        <li>
                            <p className="text-[15px] font-semibold text-foreground">1 Log in</p>
                            <p className="mt-1 text-[13px] leading-5 text-muted">
                                Use Log in on the right. Charter issues a token and keeps it for Try it requests.
                            </p>
                            <Link
                                href={stored ? (listAction?.href ?? '/docs') : loginHref(nav)}
                                className={`mt-1 inline-flex text-[13px] font-medium text-accent-text ${focusRing}`}
                            >
                                {stored ? 'Token ready' : 'Open log in →'}
                            </Link>
                        </li>
                        {listAction && (
                            <li>
                                <p className="text-[15px] font-semibold text-foreground">
                                    2 List {listable?.label.toLowerCase()} with Try it
                                </p>
                                <p className="mt-1 text-[13px] leading-5 text-muted">
                                    Open {listable?.label} List, expand Try it, and send. Charter attaches the stored
                                    token.
                                </p>
                                <Link
                                    href={listAction.href}
                                    className={`mt-1 inline-flex text-[13px] font-medium text-accent-text ${focusRing}`}
                                >
                                    Open list {listable?.label.toLowerCase()} →
                                </Link>
                            </li>
                        )}
                        {createAction && (
                            <li>
                                <p className="text-[15px] font-semibold text-foreground">3 {createAction.summary}</p>
                                <p className="mt-1 text-[13px] leading-5 text-muted">
                                    After the first list, open Create and fill the form. You never paste JSON.
                                </p>
                                <Link
                                    href={createAction.href}
                                    className={`mt-1 inline-flex text-[13px] font-medium text-accent-text ${focusRing}`}
                                >
                                    Open create →
                                </Link>
                            </li>
                        )}
                    </ol>
                </div>
                {listCurl && (
                    <div>
                        <p className="mb-2 text-[12px] font-semibold tracking-[0.08em] text-muted uppercase">
                            Or call it yourself
                        </p>
                        <RequestBlock curl={listCurl} body={null} />
                    </div>
                )}
            </section>

            <div className="mt-10 space-y-10">
                {sections.map((section) => (
                    <section key={section.id} className="max-w-[51.25rem]">
                        <div className="flex items-baseline justify-between gap-4">
                            <div className="min-w-0">
                                <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-foreground">
                                    {section.label}
                                </h2>
                                <p className="mt-1 max-w-[65ch] text-sm leading-[22px] text-muted">
                                    <InlineCode text={section.intro} />
                                </p>
                            </div>
                            {section.id !== 'resources' && (
                                <Link
                                    href={section.href}
                                    className={`shrink-0 rounded-sm text-[13px] font-medium text-accent-text underline-offset-4 hover:underline ${focusRing}`}
                                >
                                    Details →
                                </Link>
                            )}
                        </div>

                        {section.actions.length > 0 && (
                            <div className="mt-3.5">
                                <ActionList actions={section.actions} />
                            </div>
                        )}

                        {section.resources.length > 0 && (
                            <ul className="mt-4 grid gap-3 min-[720px]:grid-cols-2">
                                {section.resources.map((resource) => {
                                    const meta = resourceMeta.get(resource.name);
                                    return (
                                        <li key={resource.name}>
                                            <Link
                                                href={resource.href}
                                                className={`group flex h-full flex-col gap-1.5 rounded-[12px] border border-line bg-surface px-[18px] py-4 transition-colors hover:border-line-strong ${focusRing}`}
                                            >
                                                <span className="flex items-center justify-between gap-2">
                                                    <span className="flex min-w-0 items-center gap-2">
                                                        <span className="truncate text-[15px] font-semibold text-foreground transition-colors group-hover:text-accent-text">
                                                            {resource.label}
                                                        </span>
                                                        {resource.readOnly && <ReadOnlyBadge />}
                                                    </span>
                                                    {meta && meta.count > 0 && (
                                                        <span className="shrink-0 font-mono text-[11px] text-faint">
                                                            {meta.count} {meta.count === 1 ? 'endpoint' : 'endpoints'}
                                                        </span>
                                                    )}
                                                </span>
                                                {meta?.path && (
                                                    <code className="min-w-0 font-mono text-[12px] break-all text-faint">
                                                        {meta.path}
                                                    </code>
                                                )}
                                                {resource.description?.trim() && (
                                                    <span className="mt-0.5 text-[13px] leading-5 text-muted">
                                                        <InlineCode text={resource.description} />
                                                    </span>
                                                )}
                                            </Link>
                                        </li>
                                    );
                                })}
                            </ul>
                        )}

                        {section.actions.length === 0 && section.resources.length === 0 && (
                            <p className="mt-4 text-sm text-muted">No resources are enabled.</p>
                        )}
                    </section>
                ))}
            </div>

            <section className="mt-10 max-w-[51.25rem]">
                <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-foreground">Use with tools</h2>
                <div className="mt-3 flex flex-wrap gap-2">
                    {spec && (
                        <>
                            <a
                                href={spec.json}
                                className={`focus-ring rounded-[7px] border border-line bg-surface px-2.5 py-1 font-mono text-[12px] font-medium text-muted hover:text-foreground ${focusRing}`}
                            >
                                openapi.json
                            </a>
                            <a
                                href={spec.yaml}
                                className={`focus-ring rounded-[7px] border border-line bg-surface px-2.5 py-1 font-mono text-[12px] font-medium text-muted hover:text-foreground ${focusRing}`}
                            >
                                openapi.yaml
                            </a>
                        </>
                    )}
                    <a
                        href="/llms.txt"
                        className={`focus-ring rounded-[7px] border border-line bg-surface px-2.5 py-1 font-mono text-[12px] font-medium text-muted hover:text-foreground ${focusRing}`}
                    >
                        /llms.txt
                    </a>
                    <a
                        href="/console"
                        className={`focus-ring rounded-[7px] border border-line bg-surface px-2.5 py-1 text-[12px] font-medium text-muted hover:text-foreground ${focusRing}`}
                    >
                        Console ↗
                    </a>
                </div>
            </section>
        </DocsLayout>
    );
}

function CopyableBaseChip({ value }: { value: string }) {
    const [status, setStatus] = useState<'idle' | 'copied' | 'failed'>('idle');

    useEffect(() => {
        if (status === 'idle') return;
        const timeout = window.setTimeout(() => setStatus('idle'), 1800);
        return () => window.clearTimeout(timeout);
    }, [status]);

    const display = status === 'copied' ? 'Copied' : status === 'failed' ? 'Failed' : 'Copy';

    return (
        <div className="flex min-w-0 items-center gap-2">
            <span className="text-[11px] font-semibold tracking-[0.08em] text-muted uppercase">Base</span>
            <div className="flex min-w-0 items-center gap-1.5 rounded-[6px] border border-line bg-surface py-0.5 pr-1.5 pl-2">
                <code className="min-w-0 font-mono text-[12px] break-all text-foreground">{value}</code>
                <button
                    type="button"
                    aria-label={status === 'copied' ? 'Copied base URL' : `Copy base URL ${value}`}
                    onClick={() => {
                        if (!navigator.clipboard) {
                            setStatus('failed');
                            return;
                        }
                        void navigator.clipboard.writeText(value).then(
                            () => setStatus('copied'),
                            () => setStatus('failed'),
                        );
                    }}
                    className={`rounded px-1.5 py-0.5 text-[11px] font-medium text-muted transition-colors hover:text-foreground ${focusRing}`}
                >
                    <span aria-live="polite">{display}</span>
                </button>
            </div>
        </div>
    );
}

function paragraphs(text: string): string[] {
    return text
        .replaceAll('\r\n', '\n')
        .split(/\n\s*\n/)
        .map((paragraph) => paragraph.trim())
        .filter((paragraph) => paragraph.length > 0);
}
