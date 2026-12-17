import { DocsLayout } from '../../components/docs/DocsLayout';
import { Code, InlineCode } from '../../components/docs/InlineCode';
import { ResponseBlock } from '../../components/docs/CodeBlock';
import { SpecTable } from '../../components/docs/FieldList';
import type { DocsErrorsProps } from '../../components/docs/types';

export default function Errors({ nav, fields, statuses }: DocsErrorsProps) {
    return (
        <DocsLayout title="Errors" nav={nav} active={{ group: 'errors' }}>
            <header className="max-w-[48rem]">
                <h1 className="text-[26px] font-semibold tracking-[-0.3px] text-foreground">Errors</h1>
                <p className="mt-4 text-[15px] leading-7 text-soft">
                    A failed request returns a JSON:API error document with{' '}
                    <Code>Content-Type: application/vnd.api+json</Code>. The HTTP
                    status is the status of the first error. One response can list several errors.
                </p>
            </header>

            <div className="max-w-[48rem]">
                <SpecTable
                    title="Error document"
                    summary="Every error response uses this shape."
                    rows={fields.map((field) => ({
                        attribute: field.name,
                        type: field.type,
                        required: field.required,
                        description: field.description,
                    }))}
                />
            </div>

            <div className="mt-14 space-y-14">
                {statuses.map((status) => (
                    <section key={status.code} id={status.code} className="scroll-mt-20">
                        <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(20rem,24rem)] xl:grid-cols-[minmax(0,1fr)_minmax(22rem,26rem)] lg:gap-8">
                            <div className="min-w-0 max-w-[48rem]">
                                <h2 className="text-[17px] font-semibold tracking-[-0.2px] text-foreground">
                                    <span className="font-mono">{status.code}</span> {status.title}
                                </h2>
                                <p className="mt-3 text-[15px] leading-7 text-soft">
                                    <InlineCode text={status.summary} />
                                </p>
                            </div>
                            <ResponseBlock status={Number(status.code)} body={status.example} />
                        </div>
                    </section>
                ))}
            </div>
        </DocsLayout>
    );
}
