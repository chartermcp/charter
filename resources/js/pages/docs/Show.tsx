import { useEffect, useState } from 'react';
import { Link } from '@inertiajs/react';

import { ActionList } from '../../components/docs/ActionList';
import { InlineCode } from '../../components/docs/InlineCode';
import { MethodLabel } from '../../components/docs/MethodLabel';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { loadDocsAction } from '../../components/docs/docsMeta';
import { AttributeList, ReturnsTable } from '../../components/docs/FieldList';
import { ReadOnlyBadge } from '../../components/docs/ReadOnlyBadge';
import { TryIt, TryItActionPicker } from '../../components/docs/TryIt';
import type { DocsAction, DocsShowProps } from '../../components/docs/types';

export default function Show({ nav, resource, actions }: DocsShowProps) {
    const description = resource.description?.trim() ? resource.description : null;
    const defaultAction = actions.find((action) => action.id === 'list')?.id ?? actions[0]?.id ?? 'list';
    const [actionId, setActionId] = useState(defaultAction);
    const selected = actions.find((action) => action.id === actionId) ?? actions[0];
    const [loaded, setLoaded] = useState<DocsAction | null>(null);

    useEffect(() => {
        if (!selected) return;
        let cancelled = false;
        void loadDocsAction(selected.href).then((action) => {
            if (!cancelled) setLoaded(action);
        });
        return () => {
            cancelled = true;
        };
    }, [selected]);

    return (
        <DocsLayout
            title={resource.objectTitle}
            nav={nav}
            active={{ group: 'resource', name: resource.name, action: 'object' }}
        >
            <article>
                <div className="flex flex-col gap-7 lg:grid lg:grid-cols-[minmax(0,1fr)_minmax(21rem,24.75rem)] lg:items-start xl:grid-cols-[minmax(0,1fr)_minmax(22rem,25.5rem)] lg:gap-9">
                    <header className="order-1 min-w-0 lg:col-start-1">
                        <div className="flex flex-wrap items-center gap-2.5">
                            <h1 className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">
                                {resource.objectTitle}
                            </h1>
                            <code className="rounded-[6px] border border-line bg-surface px-2 py-0.5 font-mono text-[12px] font-medium text-muted">
                                {resource.name}
                            </code>
                            {resource.readOnly ? (
                                <ReadOnlyBadge />
                            ) : (
                                <span className="inline-flex items-center rounded-full bg-success/12 px-2 py-0.5 font-mono text-[11px] font-semibold text-[#14532D] dark:text-success">
                                    writable
                                </span>
                            )}
                            {resource.anonymous && (
                                <span className="inline-flex items-center rounded-full border border-line bg-surface px-2 py-0.5 text-[11px] font-medium text-muted">
                                    No token required
                                </span>
                            )}
                        </div>
                        {description && (
                            <p className="mt-3 max-w-[65ch] text-[15px] leading-6 break-words whitespace-pre-line text-soft">
                                <InlineCode text={description} />
                            </p>
                        )}
                        {actions.length > 0 && (
                            <nav aria-label="Resource endpoints" className="mt-4 flex flex-wrap items-center gap-2">
                                {actions.map((action) => (
                                    <Link
                                        key={action.id}
                                        href={action.href}
                                        className="focus-ring inline-flex items-center gap-2 rounded-[8px] border border-line bg-surface px-2.5 py-1.5 text-[12px] font-medium text-foreground transition-colors hover:border-line-strong hover:text-accent-text"
                                    >
                                        <MethodLabel method={action.method} />
                                        <span>{action.label}</span>
                                    </Link>
                                ))}
                            </nav>
                        )}
                    </header>

                    <div className="order-3 min-w-0 overscroll-contain max-lg:max-h-80 max-lg:overflow-y-auto lg:sticky lg:top-[84px] lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6.5rem)] lg:self-start lg:overflow-y-auto">
                        <ResponseBlock status={200} label={resource.objectTitle} body={resource.example} />
                    </div>

                    <div className="order-2 min-w-0 lg:col-start-1">
                        <AttributeList fields={resource.fields} />
                        <ReturnsTable
                            rows={resource.returns}
                            summary="A successful read returns a JSON:API resource object with these attributes."
                            withAnchors
                        />

                        <section id="actions" className="mt-10 max-w-[48rem] scroll-mt-20">
                            <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-foreground">Actions</h2>
                            <div className="mt-3">
                                <ActionList actions={actions} />
                            </div>
                        </section>
                    </div>
                </div>

                {loaded && (
                    <div className="mt-4 max-w-[52rem]">
                        <TryIt
                            action={loaded}
                            nav={nav}
                            resourceLabel={resource.label.toLowerCase()}
                            resourceHref={resource.href}
                            anonymous={resource.anonymous}
                            picker={
                                <TryItActionPicker
                                    actions={actions.map((action) => ({ id: action.id, label: action.label }))}
                                    value={actionId}
                                    onChange={setActionId}
                                />
                            }
                        />
                    </div>
                )}
            </article>
        </DocsLayout>
    );
}
