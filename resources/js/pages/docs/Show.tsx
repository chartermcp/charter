import { ActionList } from '../../components/docs/ActionList';
import { InlineCode } from '../../components/docs/InlineCode';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { AttributeList, ReturnsTable } from '../../components/docs/FieldList';
import { ReadOnlyBadge } from '../../components/docs/ReadOnlyBadge';
import type { DocsShowProps } from '../../components/docs/types';

export default function Show({ nav, resource, actions }: DocsShowProps) {
    const description = resource.description?.trim() ? resource.description : null;

    return (
        <DocsLayout title={resource.objectTitle} nav={nav} active={{ group: 'resource', name: resource.name, action: 'object' }}>
            <article>
                <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(20rem,24rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,26rem)] lg:gap-8">
                    <header className="min-w-0 lg:col-start-1">
                        <div className="flex flex-wrap items-center gap-3">
                            <h1 className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">
                                {resource.objectTitle}
                            </h1>
                            {resource.readOnly && <ReadOnlyBadge />}
                        </div>
                        <p className="mt-2 font-mono text-[13px] text-faint">{resource.name}</p>
                        {resource.anonymous && <p className="mt-2 text-sm text-muted">No token required</p>}
                        {description && (
                                <p className="mt-4 max-w-[48rem] text-[15px] leading-7 break-words whitespace-pre-line text-soft">
                                    <InlineCode text={description} />
                                </p>
                        )}
                    </header>

                    <div className="min-w-0 lg:sticky lg:top-20 lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6rem)] lg:self-start lg:overflow-y-auto">
                        <ResponseBlock status={200} body={resource.example} />
                    </div>

                    <div className="min-w-0 lg:col-start-1">
                        <AttributeList fields={resource.fields} />
                        <ReturnsTable
                            rows={resource.returns}
                            summary="A successful read returns a JSON:API resource object with these attributes."
                            withAnchors
                        />

                        <section className="mt-12 max-w-[48rem]">
                            <h2 className="text-[11px] font-medium tracking-[0.16em] text-faint uppercase">
                                Actions
                            </h2>
                            <div className="mt-3">
                                <ActionList actions={actions} />
                            </div>
                        </section>
                    </div>
                </div>
            </article>
        </DocsLayout>
    );
}
