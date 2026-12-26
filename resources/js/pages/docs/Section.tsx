import { useEffect, useState } from 'react';

import { ActionList } from '../../components/docs/ActionList';
import { InlineCode } from '../../components/docs/InlineCode';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { loadDocsAction } from '../../components/docs/docsMeta';
import { SpecTable } from '../../components/docs/FieldList';
import { TryIt, TryItActionPicker } from '../../components/docs/TryIt';
import type { DocsAction, DocsActionLink, DocsSectionProps } from '../../components/docs/types';

export default function Section({ nav, section, object, actions }: DocsSectionProps) {
    const group = section.id === 'user' ? 'user' : 'authentication';
    const tryActions = actions.filter(
        (action) => action.id !== 'issue-token' && action.id !== 'issue-token-from-session',
    );
    const defaultAction = tryActions[0]?.id ?? '';
    const [actionId, setActionId] = useState(defaultAction);
    const selected = tryActions.find((action) => action.id === actionId) ?? tryActions[0];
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
        <DocsLayout title={section.label} nav={nav} active={{ group, action: object ? 'object' : undefined }}>
            <article>
                <header className="max-w-[65ch]">
                    <h1 className="text-[28px] leading-[34px] font-semibold tracking-[-0.025em] text-foreground">
                        {section.label}
                    </h1>
                    <p className="mt-3 text-[15px] leading-6 text-soft">
                        <InlineCode text={section.intro} />
                    </p>
                </header>

                {object ? (
                    <div className="mt-9 flex flex-col gap-7 lg:grid lg:grid-cols-[minmax(0,1fr)_minmax(21rem,24.75rem)] lg:items-start xl:grid-cols-[minmax(0,1fr)_minmax(22rem,25.5rem)] lg:gap-9">
                        <div className="order-1 min-w-0 lg:col-start-1">
                            <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-foreground">
                                {object.title}
                            </h2>
                            <p className="mt-1.5 max-w-[65ch] text-[13px] leading-5 text-muted">
                                <InlineCode text={object.summary} />
                            </p>
                        </div>
                        <div className="order-3 min-w-0 overscroll-contain max-lg:max-h-80 max-lg:overflow-y-auto lg:sticky lg:top-[84px] lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6.5rem)] lg:self-start lg:overflow-y-auto">
                            <ResponseBlock status={object.status} label={object.title} body={object.example} />
                        </div>
                        <div className="order-2 min-w-0 lg:col-start-1">
                            <SpecTable
                                title="Attributes"
                                rows={object.fields.map((field) => ({
                                    attribute: field.name,
                                    type: field.type,
                                    required: field.required,
                                    description: field.description,
                                    anchorId: field.name,
                                }))}
                            />
                            <Actions actions={actions} className="mt-10" />
                        </div>
                    </div>
                ) : (
                    <Actions actions={actions} className="mt-9 max-w-[48rem]" />
                )}

                {loaded && selected && (
                    <div className="mt-4 max-w-[52rem]">
                        <TryIt
                            action={loaded}
                            nav={nav}
                            resourceLabel={section.label.toLowerCase()}
                            picker={
                                tryActions.length > 1 ? (
                                    <TryItActionPicker
                                        actions={tryActions.map((action) => ({ id: action.id, label: action.label }))}
                                        value={actionId}
                                        onChange={setActionId}
                                    />
                                ) : undefined
                            }
                        />
                    </div>
                )}
            </article>
        </DocsLayout>
    );
}

function Actions({ actions, className }: { actions: DocsActionLink[]; className: string }) {
    return (
        <section id="actions" className={`scroll-mt-20 ${className}`}>
            <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-foreground">Actions</h2>
            <div className="mt-3">
                <ActionList actions={actions} />
            </div>
        </section>
    );
}
