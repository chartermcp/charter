import { ActionList } from '../../components/docs/ActionList';
import { InlineCode } from '../../components/docs/InlineCode';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { DocsLayout } from '../../components/docs/DocsLayout';
import { SpecTable } from '../../components/docs/FieldList';
import type { DocsActionLink, DocsSectionProps } from '../../components/docs/types';

export default function Section({ nav, section, object, actions }: DocsSectionProps) {
    const group = section.id === 'user' ? 'user' : 'authentication';

    return (
        <DocsLayout title={section.label} nav={nav} active={{ group, action: object ? 'object' : undefined }}>
            <article>
                <header className="max-w-[48rem]">
                    <h1 className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">{section.label}</h1>
                    <p className="mt-3 text-[15px] leading-7 text-soft">
                        <InlineCode text={section.intro} />
                    </p>
                </header>

                {object ? (
                    <div className="mt-10 grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(20rem,24rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,26rem)] lg:gap-8">
                        <div className="min-w-0 lg:col-start-1">
                            <h2 className="text-[17px] font-semibold tracking-[-0.2px] text-foreground">
                                {object.title}
                            </h2>
                            <p className="mt-2 max-w-[48rem] text-sm leading-6 text-muted">
                                <InlineCode text={object.summary} />
                            </p>
                        </div>
                        <div className="min-w-0 lg:sticky lg:top-20 lg:col-start-2 lg:row-span-2 lg:max-h-[calc(100svh-6rem)] lg:self-start lg:overflow-y-auto">
                            <ResponseBlock status={object.status} body={object.example} />
                        </div>
                        <div className="min-w-0 lg:col-start-1">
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
                            <Actions actions={actions} className="mt-12" />
                        </div>
                    </div>
                ) : (
                    <Actions actions={actions} className="mt-10 max-w-[48rem]" />
                )}
            </article>
        </DocsLayout>
    );
}

function Actions({ actions, className }: { actions: DocsActionLink[]; className: string }) {
    return (
        <div className={className}>
            <h2 className="text-[11px] font-medium tracking-[0.16em] text-faint uppercase">Actions</h2>
            <div className="mt-3">
                <ActionList actions={actions} />
            </div>
        </div>
    );
}
